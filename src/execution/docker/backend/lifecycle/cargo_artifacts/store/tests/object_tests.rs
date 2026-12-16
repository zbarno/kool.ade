use super::*;

#[test]
fn paired_publication_stores_one_object_scoped_to_dependency_and_digest() {
    let temp = tempfile::tempdir().unwrap();
    let store = CargoArtifactStore::at(temp.path().join("cache"));
    let key = failure_key();
    let archive = small_archive(b"one shared archive");
    store.put_pair(&key, &archive).unwrap();
    let exact = key.id().unwrap();
    let dependency = key.dependency_id().unwrap();
    let digest = format!("{:x}", Sha256::digest(&archive));
    let object = store
        .root
        .join("objects")
        .join(format!("{dependency}-{exact}-{digest}"));
    assert_eq!(fs::read_dir(store.root.join("objects")).unwrap().count(), 1);
    assert_eq!(fs::read(object).unwrap(), archive);
    let entry_bytes = [&exact, &dependency]
        .into_iter()
        .flat_map(|id| fs::read_dir(store.root.join(id)).unwrap())
        .map(|entry| entry.unwrap().metadata().unwrap().len())
        .sum::<u64>();
    assert_eq!(
        store.root_size().unwrap(),
        archive.len() as u64 + entry_bytes
    );
    assert_eq!(store.get(&key).unwrap().unwrap(), archive);
    fs::remove_dir_all(store.root.join(exact)).unwrap();
    assert_eq!(store.get_reusable(&key).unwrap().unwrap().0, archive);
    assert!(!store.root.join(dependency).join("target.tar.gz").exists());
}

#[test]
#[cfg(unix)]
fn interrupted_object_publication_is_recovered_without_following_links() {
    use std::os::unix::fs::symlink;
    let temp = tempfile::tempdir().unwrap();
    let store = CargoArtifactStore::at(temp.path().join("cache"));
    let valid_key = failure_key();
    let valid_archive = small_archive(b"unrelated lookup remains available");
    store.put_pair(&valid_key, &valid_archive).unwrap();
    fs::create_dir_all(store.root.join("objects")).unwrap();
    let orphan = store.root.join("objects").join(format!(
        "{}-{}-{}",
        "a".repeat(64),
        "b".repeat(64),
        "c".repeat(64)
    ));
    fs::write(&orphan, b"interrupted object").unwrap();
    let lock = store.lock().unwrap();
    store.collect_orphan_objects().unwrap();
    assert!(!orphan.exists());
    fs2::FileExt::unlock(&lock).unwrap();

    let outside = temp.path().join("outside");
    fs::write(&outside, b"preserve").unwrap();
    let deferred_orphan = store.root.join("objects").join(format!(
        "{}-{}-{}",
        "c".repeat(64),
        "d".repeat(64),
        "e".repeat(64)
    ));
    fs::write(&deferred_orphan, b"keep until GC can scan safely").unwrap();
    symlink(&outside, store.root.join("objects").join("orphan-link")).unwrap();
    assert!(store.collect_orphan_objects().is_err());
    assert!(
        deferred_orphan.exists(),
        "GC validates the whole bounded object set before deleting"
    );
    assert_eq!(fs::read(outside).unwrap(), b"preserve");

    fs::remove_file(store.root.join("objects").join("orphan-link")).unwrap();
    let malformed_entry = store.root.join("e".repeat(64));
    fs::create_dir(&malformed_entry).unwrap();
    fs::write(
        malformed_entry.join("manifest.json"),
        b"transient or corrupt manifest",
    )
    .unwrap();
    assert!(store.collect_orphan_objects().is_err());
    assert!(
        deferred_orphan.exists(),
        "GC retains objects when manifest scanning fails"
    );
    assert_eq!(store.get(&valid_key).unwrap().unwrap(), valid_archive);
}

#[cfg(unix)]
#[test]
fn cache_object_rejects_symlink_and_hardlink_targets() {
    use std::os::unix::fs::symlink;
    let temp = tempfile::tempdir().unwrap();
    let store = CargoArtifactStore::at(temp.path().join("cache"));
    let key = failure_key();
    let archive = small_archive(b"linked object rejection");
    store.put_pair(&key, &archive).unwrap();
    let digest = format!("{:x}", Sha256::digest(&archive));
    let object = store.root.join("objects").join(format!(
        "{}-{}-{digest}",
        key.dependency_id().unwrap(),
        key.id().unwrap()
    ));
    let outside = temp.path().join("outside");
    fs::write(&outside, b"leave untouched").unwrap();
    fs::remove_file(&object).unwrap();
    symlink(&outside, &object).unwrap();
    assert!(store.get(&key).unwrap().is_none());
    assert_eq!(fs::read(&outside).unwrap(), b"leave untouched");

    fs::remove_file(&object).unwrap();
    std::fs::hard_link(&outside, &object).unwrap();
    let lock = store.lock().unwrap();
    let dependency = key.dependency_id().unwrap();
    assert!(
        store
            .get_locked(&dependency, Some(&dependency), None)
            .is_err()
    );
    fs2::FileExt::unlock(&lock).unwrap();
    assert_eq!(fs::read(&outside).unwrap(), b"leave untouched");
}

#[test]
fn corrupted_shared_object_is_rebuilt_without_cross_scope_sharing() {
    let temp = tempfile::tempdir().unwrap();
    let store = CargoArtifactStore::at(temp.path().join("cache"));
    let key = failure_key();
    let archive = small_archive(b"recover object");
    store.put_pair(&key, &archive).unwrap();
    let digest = format!("{:x}", Sha256::digest(&archive));
    let object = store.root.join("objects").join(format!(
        "{}-{}-{digest}",
        key.dependency_id().unwrap(),
        key.id().unwrap()
    ));
    fs::write(&object, b"corrupt").unwrap();
    assert!(store.get(&key).unwrap().is_none());
    store.put_pair(&key, &archive).unwrap();
    assert_eq!(store.get(&key).unwrap().unwrap(), archive);
    assert_eq!(fs::read_dir(store.root.join("objects")).unwrap().count(), 1);

    let mut another_scope = key;
    another_scope.task_id.push_str("-other");
    store.put_pair(&another_scope, &archive).unwrap();
    assert_eq!(fs::read_dir(store.root.join("objects")).unwrap().count(), 2);
}

#[test]
fn exact_manifest_cannot_be_swapped_to_another_producers_object() {
    let temp = tempfile::tempdir().unwrap();
    let store = CargoArtifactStore::at(temp.path().join("cache"));
    let key_a = failure_key();
    let mut key_b = key_a.clone();
    key_b.source_sha256 = "source-b".into();
    let archive_a = small_archive(b"producer A");
    let archive_b = small_archive(b"producer B");
    store.put_pair(&key_a, &archive_a).unwrap();
    store.put_pair(&key_b, &archive_b).unwrap();

    let manifest_path = store.root.join(key_a.id().unwrap()).join("manifest.json");
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
    let dependency = key_a.dependency_id().unwrap();
    let digest_b = format!("{:x}", Sha256::digest(&archive_b));
    manifest["archive_object"] =
        serde_json::Value::String(format!("{dependency}-{}-{digest_b}", key_b.id().unwrap()));
    manifest["archive_sha256"] = serde_json::Value::String(digest_b);
    manifest["archive_bytes"] = serde_json::Value::from(archive_b.len() as u64);
    fs::write(&manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();

    assert!(store.get(&key_a).unwrap().is_none());
    assert_eq!(store.get(&key_b).unwrap().unwrap(), archive_b);
}

#[test]
fn low_space_failed_dependency_publication_preserves_prior_exact_pair() {
    let temp = tempfile::tempdir().unwrap();
    let store = CargoArtifactStore::at(temp.path().join("cache"));
    let key = failure_key();
    let archive = small_archive(b"preserved exact output");
    store.put_pair(&key, &archive).unwrap();
    let exact = key.id().unwrap();
    let dependency = key.dependency_id().unwrap();
    fs::remove_dir_all(store.root.join(&dependency)).unwrap();

    let result = store.put_pair_with_guard_and_space(
        &key,
        &archive,
        || true,
        || Ok(FREE_SPACE_RESERVE_BYTES),
    );

    assert!(result.is_err());
    assert_eq!(store.get(&key).unwrap().unwrap(), archive);
    assert!(store.root.join(exact).exists());
    assert!(!store.root.join(dependency).exists());
    assert_eq!(fs::read_dir(store.root.join("objects")).unwrap().count(), 1);
}

#[test]
fn publication_reclaims_last_reference_during_reserve_pressure_eviction() {
    let temp = tempfile::tempdir().unwrap();
    let store = CargoArtifactStore::at(temp.path().join("cache"));
    let old_key = failure_key();
    let archive = small_archive(b"eviction frees the shared object");
    store.put_pair(&old_key, &archive).unwrap();
    let old_exact = old_key.id().unwrap();
    let old_dependency = old_key.dependency_id().unwrap();
    let old_scope = old_dependency.clone();
    let old_digest = format!("{:x}", Sha256::digest(&archive));
    let old_object = store.root.join("objects").join(format!(
        "{old_scope}-{}-{old_digest}",
        old_key.id().unwrap()
    ));
    let initial_usage = store.root_size().unwrap();

    let mut next_key = old_key;
    next_key.task_id.push_str("-replacement");
    let space_store = store.clone();
    let result = store.put_pair_with_guard_and_space(
        &next_key,
        &archive,
        || true,
        move || {
            Ok(initial_usage
                .saturating_add(FREE_SPACE_RESERVE_BYTES)
                .saturating_sub(space_store.root_size()?))
        },
    );

    assert!(
        result.is_ok(),
        "evicting both old manifests must reclaim their object"
    );
    assert!(!store.root.join(old_exact).exists());
    assert!(!store.root.join(old_dependency).exists());
    assert!(!old_object.exists());
    assert!(store.get(&next_key).unwrap().is_some());
}

#[test]
fn truncated_shared_object_requires_full_rewrite_space() {
    let temp = tempfile::tempdir().unwrap();
    let store = CargoArtifactStore::at(temp.path().join("cache"));
    let key = failure_key();
    let archive = small_archive(b"truncated objects need full replacement space");
    store.put_pair(&key, &archive).unwrap();
    let digest = format!("{:x}", Sha256::digest(&archive));
    let object = store.root.join("objects").join(format!(
        "{}-{}-{digest}",
        key.dependency_id().unwrap(),
        key.id().unwrap()
    ));
    fs::write(&object, b"bad").unwrap();

    let available = FREE_SPACE_RESERVE_BYTES + archive.len() as u64;
    let result = store.put_pair_with_guard_and_space(&key, &archive, || true, || Ok(available));
    assert!(
        result.is_err(),
        "space below archive plus manifest bytes must reject publication"
    );
    assert!(
        fs::metadata(&object).is_err(),
        "corrupt object is removed securely before reserve calculation"
    );
}

#[test]
fn cancellation_before_object_promotion_removes_owned_stages() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("cache");
    let store = CargoArtifactStore::at(root.clone());
    let key = failure_key();
    let archive = small_archive(b"cancel after object stage write");
    let objects = root.join("objects");
    let guard = || {
        fs::read_dir(&objects).ok().is_none_or(|entries| {
            !entries
                .flatten()
                .any(|entry| entry.file_name().to_string_lossy().starts_with(".stage-"))
        })
    };

    let result = store.put_pair_with_guard(&key, &archive, guard);

    assert!(result.is_err());
    assert!(fs::read_dir(&objects).unwrap().all(|entry| {
        !entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".stage-")
    }));
    assert!(!store.root.join(key.id().unwrap()).exists());
    assert!(!store.root.join(key.dependency_id().unwrap()).exists());
}
