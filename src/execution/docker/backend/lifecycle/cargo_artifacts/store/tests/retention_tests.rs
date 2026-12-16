use super::*;

#[test]
fn eviction_rechecks_authorization_after_scanning_before_retirement() {
    let temp = tempfile::tempdir().unwrap();
    let store = CargoArtifactStore::at(temp.path().join("cache"));
    let key = failure_key();
    store
        .put_pair(&key, &small_archive(b"keep until authorized eviction"))
        .unwrap();
    let entry = store.root.join(key.id().unwrap());
    let full_checks = std::sync::atomic::AtomicUsize::new(0);
    let expired = std::sync::atomic::AtomicBool::new(false);
    let full_guard = || {
        let check = full_checks.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if check == 1 {
            expired.store(true, std::sync::atomic::Ordering::Release);
        }
        true
    };
    let poll_guard = || !expired.load(std::sync::atomic::Ordering::Acquire);
    let guards = PublicationGuards {
        full: &full_guard,
        poll: &poll_guard,
    };

    assert!(store.evict_oldest(None, &guards).is_err());
    assert!(
        entry.exists(),
        "the scanned entry must survive lost authorization"
    );
    assert_eq!(full_checks.load(std::sync::atomic::Ordering::Relaxed), 2);
}
