use super::*;

#[test]
fn publication_reserve_covers_docker_minimum_and_safety_headroom() {
    use crate::execution::docker::prerequisites::DEFAULT_MINIMUM_FREE_BYTES;

    assert_eq!(
        FREE_SPACE_RESERVE_BYTES,
        DEFAULT_MINIMUM_FREE_BYTES + FREE_SPACE_SAFETY_HEADROOM_BYTES
    );
    assert!(!has_publication_space(FREE_SPACE_RESERVE_BYTES - 1, 0));
    assert!(has_publication_space(FREE_SPACE_RESERVE_BYTES, 0));
}

#[test]
fn publication_skips_when_archive_would_consume_required_free_space() {
    let archive_bytes = 128 * 1024;
    assert!(!has_publication_space(
        FREE_SPACE_RESERVE_BYTES + archive_bytes - 1,
        archive_bytes,
    ));
    assert!(has_publication_space(
        FREE_SPACE_RESERVE_BYTES + archive_bytes,
        archive_bytes,
    ));
    assert!(!has_publication_space(u64::MAX - 1, u64::MAX));
}

#[test]
fn paired_publication_skips_without_entries_when_capacity_is_insufficient() {
    let temp = tempfile::tempdir().unwrap();
    let store = CargoArtifactStore::at(temp.path().join("cache"));
    let key = failure_key();
    let archive = small_archive(b"capacity pressure fixture");
    let available_bytes = FREE_SPACE_RESERVE_BYTES + archive.len() as u64 - 1;

    let result =
        store.put_pair_with_guard_and_space(&key, &archive, || true, || Ok(available_bytes));
    let exact = key.id().unwrap();
    let dependency = key.dependency_id().unwrap();

    assert!(result.is_err());
    assert!(!store.root.join(exact).exists());
    assert!(!store.root.join(dependency).exists());
    assert_eq!(store.item_count().unwrap(), 0);
}

mod object_tests;
mod recovery_tests;
mod report_handoff_tests;
mod retention_tests;
mod validation_tests;

fn failure_key() -> CargoArtifactKeyV1 {
    use crate::execution::{
        contract::{ExecutionModeV1, ResourceBudgetV1},
        policy::ExecutionPolicyV1,
    };
    use std::collections::BTreeSet;
    CargoArtifactKeyV1 {
        project_id: "project-a".into(),
        task_id: "task-a".into(),
        mode: ExecutionModeV1::Implementation,
        image_digest: "sha256:locked".into(),
        policy: ExecutionPolicyV1::for_mode(
            ExecutionModeV1::Implementation,
            ResourceBudgetV1::default(),
            BTreeSet::new(),
        )
        .unwrap(),
        command: vec!["cargo test --locked --offline --lib focused".into()],
        working_directory_relative: ".".into(),
        environment_allowlist: BTreeSet::new(),
        dependency_cache_refs: vec![],
        build_profile: "dev-debug=0;test-debug=0;incremental=0;schema=1".into(),
        source_sha256: "source-a".into(),
        cargo_inputs_sha256: "inputs-a".into(),
        staged_git_identity: None,
        nextest_dependency_source_sha256: None,
    }
}

fn small_archive(payload: &[u8]) -> Vec<u8> {
    use flate2::{Compression, write::GzEncoder};
    let gzip = GzEncoder::new(Vec::new(), Compression::fast());
    let mut tar = tar::Builder::new(gzip);
    let mut header = tar::Header::new_gnu();
    header.set_size(payload.len() as u64);
    header.set_mode(0o600);
    header.set_cksum();
    tar.append_data(&mut header, "./debug/deps/libdependency.rlib", payload)
        .unwrap();
    tar.into_inner().unwrap().finish().unwrap()
}

#[test]
fn acquiring_lock_recovers_interrupted_staging_directory() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("cache");
    fs::create_dir(&root).unwrap();
    let stale = root.join(".stage-interrupted");
    fs::create_dir(&stale).unwrap();
    fs::write(stale.join("partial"), b"partial publication").unwrap();
    let store = CargoArtifactStore::at(root);
    let lock = store.lock().unwrap();
    assert!(!stale.exists());
    fs2::FileExt::unlock(&lock).unwrap();
}

#[test]
fn archive_validation_rejects_trailing_gzip_payload() {
    use flate2::{Compression, write::GzEncoder};
    let gzip = GzEncoder::new(Vec::new(), Compression::fast());
    let mut tar = tar::Builder::new(gzip);
    let mut header = tar::Header::new_gnu();
    header.set_size(1);
    header.set_mode(0o600);
    header.set_cksum();
    tar.append_data(&mut header, "./debug/file", &b"x"[..])
        .unwrap();
    let mut bytes = tar.into_inner().unwrap().finish().unwrap();
    bytes.extend_from_slice(b"trailing bytes");
    assert!(validate_archive(&bytes).is_err());
}

#[test]
fn cancelled_publication_is_discarded_before_atomic_rename() {
    use flate2::{Compression, write::GzEncoder};
    use sha2::{Digest, Sha256};
    let temp = tempfile::tempdir().unwrap();
    let store = CargoArtifactStore::at(temp.path().join("cache"));
    let gzip = GzEncoder::new(Vec::new(), Compression::fast());
    let mut tar = tar::Builder::new(gzip);
    let mut header = tar::Header::new_gnu();
    header.set_size(1);
    header.set_mode(0o600);
    header.set_cksum();
    tar.append_data(&mut header, "./debug/file", &b"x"[..])
        .unwrap();
    let archive = tar.into_inner().unwrap().finish().unwrap();
    let lock = store.lock().unwrap();
    let key = "a".repeat(64);
    let digest = format!("{:x}", Sha256::digest(&archive));
    let cancelled = store.put_validated_locked(&key, &archive, &digest, &|| false);
    let expired_key = "b".repeat(64);
    let expired_deadline = std::time::Instant::now() - std::time::Duration::from_millis(1);
    let expired = store.put_validated_locked(&expired_key, &archive, &digest, &|| {
        std::time::Instant::now() < expired_deadline
    });
    fs2::FileExt::unlock(&lock).unwrap();
    assert!(cancelled.is_err());
    assert!(expired.is_err());
    assert!(!store.root.join(&key).exists());
    assert!(!store.root.join(&expired_key).exists());
    assert_eq!(store.item_count().unwrap(), 0);
}

#[test]
fn expired_publication_cannot_evict_valid_entries_from_a_full_store() {
    use sha2::{Digest, Sha256};
    let temp = tempfile::tempdir().unwrap();
    let store = CargoArtifactStore::at(temp.path().join("cache"));
    let archive = small_archive(b"valid cached dependency");
    let digest = format!("{:x}", Sha256::digest(&archive));
    let lock = store.lock().unwrap();
    for index in 0..MAX_ITEMS {
        let id = format!("{index:064x}");
        store
            .put_validated_locked(&id, &archive, &digest, &|| true)
            .unwrap();
    }

    let candidate = format!("{:064x}", MAX_ITEMS + 1);
    let expired = store.put_validated_locked(&candidate, &archive, &digest, &|| false);
    let remaining = store.item_count().unwrap();
    fs2::FileExt::unlock(&lock).unwrap();

    assert!(expired.is_err());
    assert_eq!(remaining, MAX_ITEMS);
    assert!(!store.root.join(candidate).exists());
    for index in 0..MAX_ITEMS {
        let id = format!("{index:064x}");
        assert_eq!(
            fs::read(store.root.join(id).join("target.tar.gz")).unwrap(),
            archive
        );
    }
}

#[test]
fn failed_dependency_publication_preserves_exact_hit_and_valid_dependency_layer() {
    let temp = tempfile::tempdir().unwrap();
    let store = CargoArtifactStore::at(temp.path().join("cache"));
    let key = failure_key();
    let exact_hit = small_archive(b"previously successful exact source");
    let first = small_archive(b"previously validated dependency");
    let candidate = small_archive(b"candidate after failed test");
    store.put(&key, &exact_hit).unwrap();
    store
        .put_dependency_with_guard(&key, &first, || true)
        .unwrap();
    store
        .put_dependency_with_guard(&key, &candidate, || true)
        .unwrap();

    let exact = key.id().unwrap();
    let dependency = key.dependency_id().unwrap();
    let lock = store.lock().unwrap();
    let cached = store
        .get_locked(&dependency, Some(&dependency), None)
        .unwrap()
        .unwrap();
    let cached_exact = store
        .get_locked(&exact, Some(&key.dependency_id().unwrap()), Some(&exact))
        .unwrap()
        .unwrap();
    fs2::FileExt::unlock(&lock).unwrap();
    assert_eq!(cached, first);
    assert_eq!(
        cached_exact, exact_hit,
        "a failed compiler/test run cannot replace a good exact hit"
    );
}

#[test]
fn valid_exact_and_dependency_pair_is_available_for_failed_command_guard() {
    let temp = tempfile::tempdir().unwrap();
    let store = CargoArtifactStore::at(temp.path().join("cache"));
    let key = failure_key();
    let archive = small_archive(b"validated pair");
    store.put_pair(&key, &archive).unwrap();

    assert!(store.contains_available_pair(&key).unwrap());

    let mut other_source = key.clone();
    other_source.source_sha256.push_str("-changed");
    assert!(!store.contains_available_pair(&other_source).unwrap());
}

#[test]
fn dependency_probe_validates_archive_and_uses_dependency_key() {
    let temp = tempfile::tempdir().unwrap();
    let store = CargoArtifactStore::at(temp.path().join("cache"));
    let key = failure_key();
    assert!(!store.has_valid_dependency_layer(&key).unwrap());

    let archive = small_archive(b"validated dependency layer");
    store
        .put_dependency_with_guard(&key, &archive, || true)
        .unwrap();
    assert!(store.has_valid_dependency_layer(&key).unwrap());

    let mut changed_inputs = key.clone();
    changed_inputs.cargo_inputs_sha256.push_str("-changed");
    assert!(!store.has_valid_dependency_layer(&changed_inputs).unwrap());

    let dependency = key.dependency_id().unwrap();
    let dir = store.root.join(&dependency);
    let manifest_path = dir.join("manifest.json");
    let header: super::Header = serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
    let archive_path = store.archive_path(&dir, &header).unwrap();
    fs::write(&archive_path, b"corrupt").unwrap();
    assert!(!store.has_valid_dependency_layer(&key).unwrap_or(false));
}

#[test]
fn failed_command_guard_rejects_independent_dependency_object() {
    let temp = tempfile::tempdir().unwrap();
    let store = CargoArtifactStore::at(temp.path().join("cache"));
    let key = failure_key();
    let archive = small_archive(b"validated pair");
    store.put_pair(&key, &archive).unwrap();
    let dependency = key.dependency_id().unwrap();
    let manifest_path = store.root.join(&dependency).join("manifest.json");
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
    manifest["archive_object"] = serde_json::Value::String(format!(
        "{dependency}-independent-{}",
        manifest["archive_sha256"].as_str().unwrap()
    ));
    fs::write(&manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();

    assert!(!store.contains_available_pair(&key).unwrap_or(false));
}

#[test]
fn failed_command_guard_rejects_archive_size_mismatch() {
    let temp = tempfile::tempdir().unwrap();
    let store = CargoArtifactStore::at(temp.path().join("cache"));
    let key = failure_key();
    store
        .put_pair(&key, &small_archive(b"validated pair"))
        .unwrap();
    let manifest_path = store.root.join(key.id().unwrap()).join("manifest.json");
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
    manifest["archive_bytes"] = serde_json::json!(manifest["archive_bytes"].as_u64().unwrap() + 1);
    fs::write(&manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();

    assert!(!store.contains_available_pair(&key).unwrap_or(false));
}

#[cfg(unix)]
#[test]
fn lock_rejects_symlinks_and_hardlinks_without_chmod_of_target() {
    use std::os::unix::{fs::PermissionsExt, fs::symlink};
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("cache");
    fs::create_dir(&root).unwrap();
    let outside = temp.path().join("outside");
    fs::write(&outside, b"keep permissions").unwrap();
    fs::set_permissions(&outside, fs::Permissions::from_mode(0o644)).unwrap();
    symlink(&outside, root.join(".lock")).unwrap();
    let store = CargoArtifactStore::at(root.clone());
    assert!(store.lock().is_err());
    assert_eq!(
        fs::metadata(&outside).unwrap().permissions().mode() & 0o777,
        0o644
    );

    fs::remove_file(root.join(".lock")).unwrap();
    fs::hard_link(&outside, root.join(".lock")).unwrap();
    assert!(store.lock().is_err());
    assert_eq!(
        fs::metadata(&outside).unwrap().permissions().mode() & 0o777,
        0o644
    );
}

#[cfg(unix)]
#[test]
fn last_used_marker_rejects_links_without_modifying_external_file() {
    use std::os::unix::{fs::PermissionsExt, fs::symlink};
    let temp = tempfile::tempdir().unwrap();
    let entry = temp.path().join("entry");
    fs::create_dir(&entry).unwrap();
    let marker = entry.join(".last-used");
    let outside = temp.path().join("outside-marker");
    fs::write(&outside, b"untouched").unwrap();
    fs::set_permissions(&outside, fs::Permissions::from_mode(0o644)).unwrap();
    symlink(&outside, &marker).unwrap();
    assert!(touch(&entry).is_err());
    assert_eq!(fs::read(&outside).unwrap(), b"untouched");
    assert_eq!(
        fs::metadata(outside).unwrap().permissions().mode() & 0o777,
        0o644
    );
}
