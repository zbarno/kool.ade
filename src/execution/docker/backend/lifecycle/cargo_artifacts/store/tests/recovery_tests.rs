use super::*;

#[test]
fn same_key_pair_repairs_missing_or_malformed_manifest_after_interruption() {
    for interruption in 0..3 {
        let temp = tempfile::tempdir().unwrap();
        let store = CargoArtifactStore::at(temp.path().join("cache"));
        let key = failure_key();
        let archive = small_archive(b"repair after interrupted manifest update");
        store.put_pair(&key, &archive).unwrap();
        let exact_dir = store.root.join(key.id().unwrap());
        match interruption {
            0 => fs::remove_dir_all(&exact_dir).unwrap(),
            1 => fs::remove_file(exact_dir.join("manifest.json")).unwrap(),
            _ => fs::write(exact_dir.join("manifest.json"), b"incomplete").unwrap(),
        }

        store.put_pair(&key, &archive).unwrap();

        assert_eq!(store.get(&key).unwrap().unwrap(), archive);
        fs::remove_dir_all(exact_dir).unwrap();
        assert_eq!(store.get_reusable(&key).unwrap().unwrap().0, archive);
    }
}

#[test]
fn unrelated_publication_recovers_eviction_tombstone_and_invalid_manifest() {
    let temp = tempfile::tempdir().unwrap();
    let store = CargoArtifactStore::at(temp.path().join("cache"));
    fs::create_dir_all(&store.root).unwrap();
    let tombstone = store.root.join(".stage-retired-interrupted");
    fs::create_dir(&tombstone).unwrap();
    fs::write(tombstone.join("manifest.json"), b"interrupted eviction").unwrap();

    let malformed = store.root.join("f".repeat(64));
    fs::create_dir(&malformed).unwrap();
    fs::write(malformed.join("manifest.json"), b"not valid JSON").unwrap();
    let oversized = store.root.join("g".repeat(64));
    fs::create_dir(&oversized).unwrap();
    fs::write(oversized.join("manifest.json"), vec![b'x'; 16 * 1024 + 1]).unwrap();

    let key = failure_key();
    let archive = small_archive(b"unrelated write after interrupted eviction");
    store.put_pair(&key, &archive).unwrap();

    assert!(!tombstone.exists());
    assert!(!malformed.exists());
    assert!(!oversized.exists());
    assert_eq!(store.get(&key).unwrap().unwrap(), archive);
}
