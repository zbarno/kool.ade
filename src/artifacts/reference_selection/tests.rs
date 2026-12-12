use super::*;

mod independent;

#[test]
fn planner_reference_host_support_matches_locked_local_runtime_platforms() {
    assert!(supported_platform_for("linux", "x86_64"));
    assert!(supported_platform_for("linux", "aarch64"));
    assert!(!supported_platform_for("macos", "aarch64"));
    assert!(!supported_platform_for("windows", "x86_64"));
    assert!(!supported_platform_for("linux", "riscv64"));
}

fn fixture() -> (tempfile::TempDir, PlanningStore, PlannerReferenceBinding) {
    let root = tempfile::tempdir().unwrap();
    let store = PlanningStore::new(
        uuid::Uuid::new_v4(),
        root.path(),
        crate::artifacts::planning_store::StoreMode::ManagedLocal,
    );
    let binding = PlannerReferenceBinding {
        project_id: store.project_id,
        workspace_id: format!("{}:task-synthetic-1:{}", store.project_id, "a".repeat(40)),
        task_id: "task-synthetic-1".into(),
        feature_uid: "feature-uid-synthetic-1".into(),
        feature_id: "feature-synthetic-1".into(),
        spec_revision: "sha256:spec-synthetic".into(),
        plan_revision: Some("sha256:plan-synthetic".into()),
    };
    (root, store, binding)
}

#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
#[test]
fn selection_survives_reload_only_for_exact_content_and_binding() {
    // Production boundary: private planning-store write/read across restart. A pure
    // validator cannot prove durable identity, content rehash, or record corruption handling.
    // Synthetic temp store only; no Docker/SSH/provider dependency; low setup cost.
    let (_root, store, binding) = fixture();
    let content = "# Synthetic reference\n".repeat(5_000);
    store
        .atomic_write("planning/imports/reference.md", content.as_bytes())
        .unwrap();
    let selected = select(
        &store,
        "planning/imports/reference.md",
        binding.clone(),
        &store.revision().unwrap(),
    )
    .unwrap();
    assert_eq!(selected.byte_len, content.len());
    let restarted = PlanningStore::new(
        store.project_id,
        _root.path(),
        crate::artifacts::planning_store::StoreMode::ManagedLocal,
    );
    assert_eq!(load_current(&restarted, &binding).unwrap(), selected);

    let mut stale = binding.clone();
    stale.spec_revision.push_str("-changed");
    assert!(load_current(&store, &stale).unwrap_err().contains("stale"));
    store
        .atomic_write("planning/imports/reference.md", b"changed")
        .unwrap();
    assert!(
        load_current(&store, &binding)
            .unwrap_err()
            .contains("content changed")
    );
}

#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
#[test]
fn rejects_unselected_unsafe_oversized_and_corrupt_references() {
    // Production boundary: reference selection validator and durable record reload.
    // Temp filesystem provides symlink/path semantics; no external service; low setup cost.
    let (_root, store, binding) = fixture();
    assert!(
        load_current(&store, &binding)
            .unwrap_err()
            .contains("No selected")
    );
    store
        .atomic_write(
            "planning/imports/large.md",
            &vec![b'x'; MAX_IMPORTED_REFERENCE_BYTES + 1],
        )
        .unwrap();
    let revision = store.revision().unwrap();
    assert!(
        select(
            &store,
            "planning/imports/large.md",
            binding.clone(),
            &revision
        )
        .unwrap_err()
        .contains("256 KiB")
    );
    assert!(
        select(
            &store,
            "planning/imports/../large.md",
            binding.clone(),
            &revision
        )
        .is_err()
    );
    #[cfg(unix)]
    {
        let outside = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(outside.path(), b"outside synthetic text").unwrap();
        std::os::unix::fs::symlink(outside.path(), store.root.join("planning/imports/link.md"))
            .unwrap();
        assert!(
            select(
                &store,
                "planning/imports/link.md",
                binding.clone(),
                &revision
            )
            .is_err()
        );
        std::fs::remove_file(store.root.join("planning/imports/link.md")).unwrap();
    }
    store
        .atomic_write("planning/imports/reference.md", b"synthetic")
        .unwrap();
    select(
        &store,
        "planning/imports/reference.md",
        binding.clone(),
        &store.revision().unwrap(),
    )
    .unwrap();
    store
        .atomic_write(record_path(&binding), b"not-json")
        .unwrap();
    assert!(
        load_current(&store, &binding)
            .unwrap_err()
            .contains("corrupt")
    );
}

#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
#[test]
fn immutable_lease_returns_bounded_utf8_chunks_with_digest_and_offsets() {
    // Production boundary: provider-facing byte-offset chunk contract backed by a
    // durable selection. Unit validation is sufficient; no external service; low setup cost.
    let (_root, store, binding) = fixture();
    let content = format!("{}é", "x".repeat(MAX_REFERENCE_CHUNK_BYTES - 1));
    store
        .atomic_write("planning/imports/reference.md", content.as_bytes())
        .unwrap();
    select(
        &store,
        "planning/imports/reference.md",
        binding.clone(),
        &store.revision().unwrap(),
    )
    .unwrap();
    let lease = prepare_lease(&store, &binding).unwrap().unwrap();
    store
        .atomic_write("planning/imports/reference.md", b"new synthetic content")
        .unwrap();
    assert_eq!(lease.total_bytes(), content.len());
    assert!(
        load_current(&store, &binding)
            .unwrap_err()
            .contains("content changed")
    );
    let first = lease
        .chunk(&PlannerReferenceChunkRequest { offset: 0 })
        .unwrap();
    assert!(first.text.len() <= MAX_REFERENCE_CHUNK_BYTES);
    assert_eq!(first.text, "x".repeat(MAX_REFERENCE_CHUNK_BYTES - 1));
    assert_eq!(first.next_offset, MAX_REFERENCE_CHUNK_BYTES - 1);
    assert!(!first.complete);
    let last = lease
        .chunk(&PlannerReferenceChunkRequest {
            offset: first.next_offset,
        })
        .unwrap();
    assert_eq!(last.text, "é");
    assert_eq!(last.sha256, lease.sha256);
    assert_eq!(last.next_offset, content.len());
    assert!(last.complete);
    assert!(
        lease
            .chunk(&PlannerReferenceChunkRequest {
                offset: content.len() - 1
            })
            .is_err()
    );
    assert!(
        serde_json::from_str::<PlannerReferenceChunkRequest>(
            r#"{"offset":0,"path":"planning/imports/other.md"}"#
        )
        .is_err()
    );
}

#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
#[test]
fn replacement_and_exact_clear_revoke_live_leases_across_store_instances() {
    let (_root, store, binding) = fixture();
    store
        .atomic_write("planning/imports/first.md", b"first synthetic")
        .unwrap();
    store
        .atomic_write("planning/imports/second.md", b"second synthetic")
        .unwrap();
    let second_instance = PlanningStore::new(
        store.project_id,
        _root.path(),
        crate::artifacts::planning_store::StoreMode::ManagedLocal,
    );
    select(
        &second_instance,
        "planning/imports/first.md",
        binding.clone(),
        &store.revision().unwrap(),
    )
    .unwrap();
    let first_lease = prepare_lease(&store, &binding).unwrap().unwrap();
    select(
        &store,
        "planning/imports/second.md",
        binding.clone(),
        &store.revision().unwrap(),
    )
    .unwrap();
    assert!(
        first_lease
            .chunk(&PlannerReferenceChunkRequest { offset: 0 })
            .unwrap_err()
            .contains("stale")
    );
    let second_lease = prepare_lease(&store, &binding).unwrap().unwrap();
    clear(&store, &binding, &store.revision().unwrap()).unwrap();
    assert!(
        second_lease
            .chunk(&PlannerReferenceChunkRequest { offset: 0 })
            .unwrap_err()
            .contains("stale")
    );
}

#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
#[test]
fn same_byte_reselection_fences_old_lease_and_chunk_ordering() {
    let (_root, store, binding) = fixture();
    store
        .atomic_write("planning/imports/reference.md", b"same synthetic bytes")
        .unwrap();
    select(
        &store,
        "planning/imports/reference.md",
        binding.clone(),
        &store.revision().unwrap(),
    )
    .unwrap();
    let old = prepare_lease(&store, &binding).unwrap().unwrap();
    let before = old.generation;
    let other_instance = PlanningStore::new(
        store.project_id,
        _root.path(),
        crate::artifacts::planning_store::StoreMode::ManagedLocal,
    );
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
    let worker_barrier = barrier.clone();
    let reader = std::thread::spawn(move || {
        worker_barrier.wait();
        old.chunk(&PlannerReferenceChunkRequest { offset: 0 })
    });
    barrier.wait();
    select(
        &other_instance,
        "planning/imports/reference.md",
        binding.clone(),
        &other_instance.revision().unwrap(),
    )
    .unwrap();
    let raced_read = reader.join().unwrap();
    assert!(raced_read.is_ok() || raced_read.unwrap_err().contains("stale"));
    let current = prepare_lease(&store, &binding).unwrap().unwrap();
    assert_ne!(before, current.generation);
    assert!(
        current
            .chunk(&PlannerReferenceChunkRequest { offset: 0 })
            .is_ok()
    );
}

#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
#[test]
fn no_selection_is_distinct_from_malformed_persisted_selection_after_reload() {
    let (_root, store, binding) = fixture();
    assert!(
        !has_selection(
            &store,
            binding.project_id,
            &binding.task_id,
            &binding.feature_id
        )
        .unwrap()
    );
    store
        .atomic_write("planning/imports/reference.md", b"synthetic")
        .unwrap();
    select(
        &store,
        "planning/imports/reference.md",
        binding.clone(),
        &store.revision().unwrap(),
    )
    .unwrap();
    let restarted = PlanningStore::new(
        store.project_id,
        _root.path(),
        crate::artifacts::planning_store::StoreMode::ManagedLocal,
    );
    assert!(
        has_selection(
            &restarted,
            binding.project_id,
            &binding.task_id,
            &binding.feature_id
        )
        .unwrap()
    );
    store
        .atomic_write(record_path(&binding), b"malformed")
        .unwrap();
    assert!(
        prepare_lease(&store, &binding)
            .unwrap_err()
            .contains("corrupt")
    );
}

#[test]
fn feature_lookup_fails_closed_on_corrupt_or_unreadable_selection_records() {
    let (_root, store, binding) = fixture();
    assert!(!has_selection_for_feature(&store, &binding.feature_uid, &binding.feature_id).unwrap());

    // Unrelated extensions are outside the record format and remain ignorable.
    store
        .atomic_write("state/planner-reference_selections/notes.txt", b"ignored")
        .unwrap();
    assert!(!has_selection_for_feature(&store, &binding.feature_uid, &binding.feature_id).unwrap());

    let canonical_path = record_path(&binding);
    store.atomic_write(&canonical_path, b"not-json").unwrap();
    let error =
        has_selection_for_feature(&store, &binding.feature_uid, &binding.feature_id).unwrap_err();
    assert_eq!(error, "Selected Planner reference state is unavailable");

    store.remove(&canonical_path).unwrap();
    std::fs::create_dir_all(store.root.join(&canonical_path)).unwrap();
    let error =
        has_selection_for_feature(&store, &binding.feature_uid, &binding.feature_id).unwrap_err();
    assert_eq!(error, "Selected Planner reference state is unavailable");
}

#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
#[test]
fn stale_clear_cannot_remove_a_newer_selection() {
    // Production boundary: writer-fenced local UI command must not erase a selection
    // made after the displayed card revision. Temp store only; no external service.
    let (_root, store, binding) = fixture();
    store
        .atomic_write("planning/imports/first.md", b"first synthetic")
        .unwrap();
    store
        .atomic_write("planning/imports/second.md", b"second synthetic")
        .unwrap();
    select(
        &store,
        "planning/imports/first.md",
        binding.clone(),
        &store.revision().unwrap(),
    )
    .unwrap();
    let stale_revision = store.revision().unwrap();
    select(
        &store,
        "planning/imports/second.md",
        binding.clone(),
        &stale_revision,
    )
    .unwrap();
    assert!(clear(&store, &binding, &stale_revision).is_err());
    assert_eq!(
        load_current(&store, &binding).unwrap().relative_path,
        "planning/imports/second.md"
    );
}

#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
#[test]
fn clearing_selection_keeps_import_for_recovery_and_reselection() {
    // Production boundary: operator revocation affects the binding but preserves source data.
    // Temp store only; no external service; low setup cost.
    let (_root, store, binding) = fixture();
    store
        .atomic_write(
            "planning/imports/reference.md",
            b"recoverable synthetic text",
        )
        .unwrap();
    select(
        &store,
        "planning/imports/reference.md",
        binding.clone(),
        &store.revision().unwrap(),
    )
    .unwrap();
    clear(&store, &binding, &store.revision().unwrap()).unwrap();
    assert!(
        load_current(&store, &binding)
            .unwrap_err()
            .contains("No selected")
    );
    assert_eq!(
        store.read("planning/imports/reference.md").unwrap(),
        b"recoverable synthetic text"
    );
    select(
        &store,
        "planning/imports/reference.md",
        binding.clone(),
        &store.revision().unwrap(),
    )
    .unwrap();
    assert!(load_current(&store, &binding).is_ok());
}
