use super::*;

fn snapshot() -> CacheSnapshot {
    let source = tempfile::tempdir().unwrap();
    fs::write(source.path().join("index.cache"), b"verified packages").unwrap();
    CacheSnapshot::capture(
        source.path(),
        "11111111-1111-4111-8111-111111111111",
        crate::execution::contract::DependencyCacheEcosystemV1::Npm,
        "22222222-2222-4222-8222-222222222222",
        "sha256:lockfile",
        "amd64",
        "local",
    )
    .unwrap()
}

#[test]
fn stored_cache_snapshot_round_trips_only_for_its_dependency_request_and_ref() {
    let root = tempfile::tempdir().unwrap();
    let store = DependencyCacheSnapshotStore::new(root.path().join("snapshots"));
    let snapshot = snapshot();

    let request_id = "dependency-33333333-3333-4333-8333-333333333333";
    store.put(request_id, &snapshot).unwrap();
    let restored = store.get(request_id, &snapshot.cache_ref).unwrap();
    assert_eq!(restored.archive, snapshot.archive);
    assert_eq!(restored.manifest, snapshot.manifest);
    assert!(
        store
            .get(
                "dependency-44444444-4444-4444-8444-444444444444",
                &snapshot.cache_ref
            )
            .is_err()
    );

    let mut changed_ref = snapshot.cache_ref.clone();
    changed_ref.target_id = "other-target".into();
    assert!(store.get(request_id, &changed_ref).is_err());
}

#[test]
fn cached_snapshot_cannot_be_loaded_under_another_task_project_or_request_identity() {
    let root = tempfile::tempdir().unwrap();
    let store = DependencyCacheSnapshotStore::new(root.path().join("snapshots"));
    let snapshot = snapshot();
    let request_id = "dependency-33333333-3333-4333-8333-333333333333";
    store.put(request_id, &snapshot).unwrap();

    assert!(
        store
            .get(
                "dependency-44444444-4444-4444-8444-444444444444",
                &snapshot.cache_ref,
            )
            .is_err(),
        "a different dependency request cannot address the selected cache"
    );

    let mut other_task = snapshot.cache_ref.clone();
    other_task.task_id = "55555555-5555-4555-8555-555555555555".into();
    assert!(
        store.get(request_id, &other_task).is_err(),
        "a cache reference rewritten for another task cannot address the selected cache"
    );

    let mut other_project = snapshot.cache_ref.clone();
    other_project.project_id = "66666666-6666-4666-8666-666666666666".into();
    assert!(
        store.get(request_id, &other_project).is_err(),
        "a cache reference rewritten for another project cannot address the selected cache"
    );
}

#[test]
fn cache_store_accepts_legacy_uuid_and_rejects_malformed_dependency_request_ids() {
    let root = tempfile::tempdir().unwrap();
    let store = DependencyCacheSnapshotStore::new(root.path().join("snapshots"));
    let snapshot = snapshot();
    let legacy_id = "33333333-3333-4333-8333-333333333333";
    store.put(legacy_id, &snapshot).unwrap();
    assert!(store.get(legacy_id, &snapshot.cache_ref).is_ok());
    assert!(store.put("dependency-not-a-uuid", &snapshot).is_err());
}

#[cfg(windows)]
#[test]
fn stored_cache_snapshot_refreshes_an_existing_access_marker_on_windows() {
    let root = tempfile::tempdir().unwrap();
    let store = DependencyCacheSnapshotStore::new(root.path().join("snapshots"));
    let snapshot = snapshot();
    let request_id = "dependency-33333333-3333-4333-8333-333333333333";

    store.put(request_id, &snapshot).unwrap();
    store.get(request_id, &snapshot.cache_ref).unwrap();
    store.put(request_id, &snapshot).unwrap();
}

#[test]
fn stored_cache_snapshot_rejects_archive_corruption() {
    let root = tempfile::tempdir().unwrap();
    let store = DependencyCacheSnapshotStore::new(root.path().join("snapshots"));
    let snapshot = snapshot();
    let request_id = "dependency-33333333-3333-4333-8333-333333333333";
    store.put(request_id, &snapshot).unwrap();
    let directory = store.snapshot_dir(request_id, &snapshot.cache_ref).unwrap();
    assert!(
        store
            .check_retained(request_id, &snapshot.cache_ref)
            .is_ok()
    );
    let mut archive = snapshot.archive.clone();
    archive[0] ^= 1;
    fs::write(directory.join("snapshot.tar"), archive).unwrap();
    assert!(
        store
            .check_retained(request_id, &snapshot.cache_ref)
            .is_ok()
    );
    assert!(store.get(request_id, &snapshot.cache_ref).is_err());

    fs::write(directory.join("snapshot.tar"), b"tampered").unwrap();
    assert!(
        store
            .check_retained(request_id, &snapshot.cache_ref)
            .is_err()
    );
    assert!(store.get(request_id, &snapshot.cache_ref).is_err());
}

#[test]
fn stored_cache_snapshot_rejects_a_changed_manifest() {
    let root = tempfile::tempdir().unwrap();
    let store = DependencyCacheSnapshotStore::new(root.path().join("snapshots"));
    let snapshot = snapshot();
    let request_id = "dependency-33333333-3333-4333-8333-333333333333";
    store.put(request_id, &snapshot).unwrap();
    let directory = store.snapshot_dir(request_id, &snapshot.cache_ref).unwrap();
    let manifest_path = directory.join("manifest.json");
    let mut header: serde_json::Value =
        serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
    header["manifest"]["archive_sha256"] = serde_json::Value::String("0".repeat(64));
    fs::write(&manifest_path, serde_json::to_vec(&header).unwrap()).unwrap();
    assert!(store.get(request_id, &snapshot.cache_ref).is_err());
}

#[test]
fn snapshot_retention_validates_but_excludes_the_bounded_receipt_directory() {
    let root = tempfile::tempdir().unwrap();
    let store = DependencyCacheSnapshotStore::new(root.path().join("snapshots"));
    fs::create_dir_all(&store.root).unwrap();
    let receipts = store.root.join("receipts");
    fs::create_dir(&receipts).unwrap();
    for index in 0..512 {
        fs::write(receipts.join(format!("{index:064x}.json")), b"{}").unwrap();
    }
    store.ensure_capacity_for(1, 1).unwrap();
    assert_eq!(fs::read_dir(receipts).unwrap().count(), 512);
}

#[cfg(unix)]
#[test]
fn cache_snapshot_store_rejects_a_symlink_root() {
    use std::os::unix::fs::symlink;

    let root = tempfile::tempdir().unwrap();
    let external = tempfile::tempdir().unwrap();
    let store_root = root.path().join("snapshots");
    symlink(external.path(), &store_root).unwrap();
    let store = DependencyCacheSnapshotStore::new(store_root);
    assert!(
        store
            .put(
                "dependency-33333333-3333-4333-8333-333333333333",
                &snapshot()
            )
            .is_err()
    );
    assert!(
        store
            .get(
                "dependency-33333333-3333-4333-8333-333333333333",
                &snapshot().cache_ref
            )
            .is_err()
    );
}

#[test]
fn cache_snapshot_store_evicts_the_least_recently_used_snapshot_at_capacity() {
    let root = tempfile::tempdir().unwrap();
    let store = DependencyCacheSnapshotStore::new(root.path().join("snapshots"));
    store.ensure_private_root().unwrap();
    for index in 0..MAX_STORED_SNAPSHOTS {
        let directory = store.root.join(format!("{index:064x}"));
        fs::create_dir(&directory).unwrap();
        fs::write(directory.join("manifest.json"), b"{}").unwrap();
        fs::write(directory.join("snapshot.tar"), b"cache").unwrap();
        fs::write(directory.join(".last-used"), (index as u64).to_be_bytes()).unwrap();
    }
    touch_last_used(&store.root.join(format!("{:064x}", 0))).unwrap();
    store.ensure_capacity_for(12, 128).unwrap();

    assert!(store.root.join(format!("{:064x}", 0)).exists());
    assert!(!store.root.join(format!("{:064x}", 1)).exists());
    assert_eq!(
        fs::read_dir(&store.root)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_type().unwrap().is_dir())
            .count(),
        MAX_STORED_SNAPSHOTS - 1
    );
}

#[test]
fn oversized_cache_snapshot_does_not_evict_existing_snapshots() {
    let root = tempfile::tempdir().unwrap();
    let store = DependencyCacheSnapshotStore::new(root.path().join("snapshots"));
    store.ensure_private_root().unwrap();
    let existing = store.root.join(format!("{:064x}", 0));
    fs::create_dir(&existing).unwrap();
    fs::write(existing.join("manifest.json"), b"{}").unwrap();
    fs::write(existing.join("snapshot.tar"), b"cache").unwrap();

    assert!(
        store
            .ensure_capacity_for(MAX_STORED_BYTES as usize, 128)
            .is_err()
    );
    assert!(existing.exists());
}
