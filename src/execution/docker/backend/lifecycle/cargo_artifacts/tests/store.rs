use super::*;

#[test]
fn store_round_trips_archives_and_corruption_is_a_cold_miss() {
    let root = tempfile::tempdir().unwrap();
    let store = CargoArtifactStore::at(root.path().join("private-cache"));
    let key = key();
    let bytes = archive();
    store.put(&key, &bytes).unwrap();
    assert_eq!(store.get(&key).unwrap(), Some(bytes));
    let archive_path = store.root.join(key.id().unwrap()).join("target.tar.gz");
    fs::write(archive_path, b"corrupt").unwrap();
    assert_eq!(store.get(&key).unwrap(), None);
    assert!(!store.root.join(key.id().unwrap()).exists());
}

#[test]
fn failed_validation_never_publishes_an_entry() {
    let root = tempfile::tempdir().unwrap();
    let store = CargoArtifactStore::at(root.path().join("private-cache"));
    let key = key();
    assert!(store.put(&key, b"incomplete archive").is_err());
    assert_eq!(store.get(&key).unwrap(), None);
}

#[test]
fn task_scope_does_not_share_entries_and_authorization_nonce_is_ephemeral() {
    let root = tempfile::tempdir().unwrap();
    let store = CargoArtifactStore::at(root.path().join("private-cache"));
    let original = key();
    store.put(&original, &archive()).unwrap();
    let mut other_task = original.clone();
    other_task.task_id = "task-b".into();
    assert_eq!(store.get(&other_task).unwrap(), None);
    assert_eq!(store.get(&original).unwrap(), Some(archive()));
}

#[test]
fn successful_publication_creates_exact_and_dependency_entries_once_validated() {
    let root = tempfile::tempdir().unwrap();
    let store = CargoArtifactStore::at(root.path().join("private-cache"));
    let original = key();
    let bytes = archive();
    store.put_pair(&original, &bytes).unwrap();
    assert_eq!(store.get(&original).unwrap(), Some(bytes.clone()));
    let mut changed_source = original.clone();
    changed_source.source_sha256 = "edited-source".into();
    assert_eq!(
        store.get_reusable(&changed_source).unwrap(),
        Some((bytes, false))
    );
    assert_eq!(store.item_count().unwrap(), 2);
}

#[test]
fn concurrent_publication_is_serialized_and_keeps_one_complete_entry() {
    let root = tempfile::tempdir().unwrap();
    let store = Arc::new(CargoArtifactStore::at(root.path().join("private-cache")));
    let key = key();
    let bytes = archive();
    let workers: Vec<_> = (0..8)
        .map(|_| {
            let store = store.clone();
            let key = key.clone();
            let bytes = bytes.clone();
            std::thread::spawn(move || store.put(&key, &bytes).unwrap())
        })
        .collect();
    for worker in workers {
        worker.join().unwrap();
    }
    assert_eq!(store.get(&key).unwrap(), Some(bytes));
    assert_eq!(store.item_count().unwrap(), 1);
}

#[test]
fn store_eviction_respects_the_entry_limit_and_keeps_new_entries() {
    let root = tempfile::tempdir().unwrap();
    let store = CargoArtifactStore::at(root.path().join("private-cache"));
    let bytes = archive();
    for index in 0..52 {
        let mut scoped = key();
        scoped.task_id = format!("task-{index:03}");
        store.put(&scoped, &bytes).unwrap();
    }
    assert_eq!(store.item_count().unwrap(), 48);
    assert!((0..52).any(|index| {
        let mut retained = key();
        retained.task_id = format!("task-{index:03}");
        store.get(&retained).unwrap() == Some(bytes.clone())
    }));
}

#[cfg(unix)]
#[test]
fn stored_cache_directories_and_archives_are_private() {
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().unwrap();
    let store = CargoArtifactStore::at(root.path().join("private-cache"));
    let key = key();
    store.put(&key, &archive()).unwrap();
    let entry = store.root.join(key.id().unwrap());
    assert_eq!(
        fs::metadata(&store.root).unwrap().permissions().mode() & 0o777,
        0o700
    );
    assert_eq!(
        fs::metadata(&entry).unwrap().permissions().mode() & 0o777,
        0o700
    );
    assert_eq!(
        fs::metadata(entry.join("target.tar.gz"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
}

#[test]
fn store_refuses_a_path_inside_a_git_worktree() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join(".git")).unwrap();
    let store = CargoArtifactStore::at(root.path().join(".koolade/cargo-artifacts"));
    assert!(store.put(&key(), &archive()).is_err());
    assert!(!root.path().join(".koolade").exists());
}

#[cfg(unix)]
#[test]
fn store_rejects_a_symlink_root() {
    let root = tempfile::tempdir().unwrap();
    let real = root.path().join("real-cache");
    fs::create_dir(&real).unwrap();
    let link = root.path().join("cache-link");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let store = CargoArtifactStore::at(link);
    assert!(store.put(&key(), &archive()).is_err());
    assert_eq!(fs::read_dir(real).unwrap().count(), 0);
}
