use super::*;

fn verification_key(command: &str) -> CargoArtifactKeyV1 {
    use crate::execution::{
        contract::{ExecutionModeV1, ResourceBudgetV1},
        policy::ExecutionPolicyV1,
    };
    let mut key = failure_key();
    key.mode = ExecutionModeV1::Verification;
    key.policy = ExecutionPolicyV1::for_mode(
        ExecutionModeV1::Verification,
        ResourceBudgetV1::default(),
        std::collections::BTreeSet::new(),
    )
    .unwrap();
    key.command = vec![command.into()];
    key
}

#[test]
fn doc_lookup_reuses_only_the_exact_same_source_nextest_producer() {
    let temp = tempfile::tempdir().unwrap();
    let store = CargoArtifactStore::at(temp.path().join("cache"));
    let producer =
        verification_key("cargo +1.98.1 nextest run --locked --all-targets --no-fail-fast");
    let request = verification_key("cargo +1.98.1 test --locked --doc");
    let archive = small_archive(b"validated nextest dependency layer");
    store.put_pair(&producer, &archive).unwrap();

    let (reused, exact_source) = store.get_reusable(&request).unwrap().unwrap();
    assert_eq!(reused, archive);
    assert!(
        !exact_source,
        "the doc lookup must refresh workspace mtimes"
    );

    let mut changed_source = request.clone();
    changed_source.source_sha256 = "different-source".into();
    assert!(store.get_reusable(&changed_source).unwrap().is_none());
}

#[test]
fn doc_lookup_keeps_same_command_dependency_reuse_without_nextest() {
    let temp = tempfile::tempdir().unwrap();
    let store = CargoArtifactStore::at(temp.path().join("cache"));
    let producer = verification_key("cargo +1.98.1 test --locked --doc");
    let mut request = producer.clone();
    request.source_sha256 = "later-source".into();
    let archive = small_archive(b"same-command doc dependency layer");
    store.put_pair(&producer, &archive).unwrap();

    let (reused, exact_source) = store.get_reusable(&request).unwrap().unwrap();
    assert_eq!(reused, archive);
    assert!(!exact_source);
}

#[test]
fn nextest_last_resort_reuses_only_the_focused_verification_producer() {
    let temp = tempfile::tempdir().unwrap();
    let store = CargoArtifactStore::at(temp.path().join("cache"));
    let mut request =
        verification_key("cargo +1.98.1 nextest run --locked --all-targets --no-fail-fast");
    request.nextest_dependency_source_sha256 = Some("without-generated-targets".into());
    let mut producer = request.clone();
    producer.command = vec!["cargo test --locked --offline --lib example_test".into()];
    producer.source_sha256 = "without-generated-targets".into();
    producer.nextest_dependency_source_sha256 = None;
    let archive = small_archive(b"focused verification dependencies");
    store.put_pair(&producer, &archive).unwrap();
    let (reused, exact_source) = store.get_reusable(&request).unwrap().unwrap();
    assert_eq!(reused, archive);
    assert!(!exact_source);

    let mut unrelated = request.clone();
    unrelated.nextest_dependency_source_sha256 = Some("changed-workspace-source".into());
    assert!(store.get_reusable(&unrelated).unwrap().is_none());
    let mut other_toolchain = request.clone();
    other_toolchain.command[0] =
        "cargo +1.99.0 nextest run --locked --all-targets --no-fail-fast".into();
    assert!(other_toolchain.focused_test_nextest_producer().is_none());
    let mut other_mode = request.clone();
    other_mode.mode = crate::execution::contract::ExecutionModeV1::Implementation;
    assert!(other_mode.focused_test_nextest_producer().is_none());
    let mut other_features = request.clone();
    other_features.command[0].push_str(" --features extra");
    assert!(other_features.focused_test_nextest_producer().is_none());
    let mut wrapped = request.clone();
    wrapped.command[0] = format!("/bin/sh -c '{}'", wrapped.command[0]);
    assert!(wrapped.focused_test_nextest_producer().is_none());
    let mut wrong_policy = request.clone();
    wrong_policy.policy = crate::execution::policy::ExecutionPolicyV1::for_scoped_workspace_write(
        crate::execution::contract::ExecutionModeV1::Verification,
        crate::execution::contract::ResourceBudgetV1::default(),
        "task-clone".into(),
    )
    .unwrap();
    assert!(wrong_policy.focused_test_nextest_producer().is_none());
}

#[test]
fn doc_lookup_rejects_nextest_variants_and_other_producer_commands() {
    let temp = tempfile::tempdir().unwrap();
    let store = CargoArtifactStore::at(temp.path().join("cache"));
    let request = verification_key("cargo +1.98.1 test --locked --doc");
    let variant = verification_key(
        "cargo +1.98.1 nextest run --locked --all-targets --no-fail-fast --offline",
    );
    store
        .put_pair(&variant, &small_archive(b"must not be reused"))
        .unwrap();
    assert!(store.get_reusable(&request).unwrap().is_none());

    let mismatched_pin =
        verification_key("cargo +1.99.0 nextest run --locked --all-targets --no-fail-fast");
    store
        .put_pair(&mismatched_pin, &small_archive(b"mismatched toolchain"))
        .unwrap();
    assert!(store.get_reusable(&request).unwrap().is_none());
}

#[test]
fn reusable_lookup_recovers_recent_exact_producer_after_dependency_alias_eviction() {
    let temp = tempfile::tempdir().unwrap();
    let store = CargoArtifactStore::at(temp.path().join("cache"));
    let older = failure_key();
    let mut newer = older.clone();
    newer.source_sha256 = "source-b".into();
    let mut request = older.clone();
    request.source_sha256 = "source-c".into();
    let old_archive = small_archive(b"older exact producer");
    let new_archive = small_archive(b"newer exact producer");
    store.put_pair(&older, &old_archive).unwrap();
    store.put_pair(&newer, &new_archive).unwrap();
    let alias = store.root.join(older.dependency_id().unwrap());
    fs::remove_dir_all(&alias).unwrap();
    set_last_used(&store.root.join(older.id().unwrap()), 10);
    set_last_used(&store.root.join(newer.id().unwrap()), 20);

    let (recovered, exact_hit) = store.get_reusable(&request).unwrap().unwrap();

    assert_eq!(recovered, new_archive);
    assert!(
        !exact_hit,
        "a recovered dependency layer refreshes workspace mtimes"
    );
}

#[test]
fn reusable_lookup_does_not_recover_from_another_dependency_scope() {
    let temp = tempfile::tempdir().unwrap();
    let store = CargoArtifactStore::at(temp.path().join("cache"));
    let producer = failure_key();
    let mut request = failure_key();
    request.project_id = "project-b".into();
    let archive = small_archive(b"different dependency scope");
    store.put_pair(&producer, &archive).unwrap();
    fs::remove_dir_all(store.root.join(producer.dependency_id().unwrap())).unwrap();

    assert!(store.get_reusable(&request).unwrap().is_none());
}

#[cfg(unix)]
#[test]
fn reusable_recovery_fails_closed_on_symlinked_shared_object() {
    use std::os::unix::fs::symlink;
    let temp = tempfile::tempdir().unwrap();
    let store = CargoArtifactStore::at(temp.path().join("cache"));
    let key = failure_key();
    let archive = small_archive(b"do not follow object link");
    store.put_pair(&key, &archive).unwrap();
    let mut request = key.clone();
    request.source_sha256 = "different-source".into();
    let exact = key.id().unwrap();
    let scope = key.dependency_id().unwrap();
    fs::remove_dir_all(store.root.join(&scope)).unwrap();
    let manifest: Header =
        serde_json::from_slice(&fs::read(store.root.join(exact).join("manifest.json")).unwrap())
            .unwrap();
    let object = store
        .root
        .join("objects")
        .join(manifest.archive_object.unwrap());
    let outside = temp.path().join("outside");
    fs::write(&outside, &archive).unwrap();
    fs::remove_file(&object).unwrap();
    symlink(&outside, &object).unwrap();

    assert!(store.get_reusable(&request).unwrap().is_none());
    assert_eq!(fs::read(outside).unwrap(), archive);
}

#[test]
fn reusable_recovery_fails_closed_on_corrupt_candidate_without_retiring_it() {
    let temp = tempfile::tempdir().unwrap();
    let store = CargoArtifactStore::at(temp.path().join("cache"));
    let producer = failure_key();
    let mut request = producer.clone();
    request.source_sha256 = "different-source".into();
    let archive = small_archive(b"archive whose shared object will be corrupted");
    store.put_pair(&producer, &archive).unwrap();
    let mut unrelated = failure_key();
    unrelated.project_id = "project-unrelated".into();
    let unrelated_archive = small_archive(b"unrelated valid producer");
    store.put_pair(&unrelated, &unrelated_archive).unwrap();
    let exact_dir = store.root.join(producer.id().unwrap());
    let unrelated_dir = store.root.join(unrelated.id().unwrap());
    let scope = producer.dependency_id().unwrap();
    fs::remove_dir_all(store.root.join(&scope)).unwrap();
    let manifest: Header =
        serde_json::from_slice(&fs::read(exact_dir.join("manifest.json")).unwrap()).unwrap();
    let object_path = store
        .root
        .join("objects")
        .join(manifest.archive_object.unwrap());
    let mut corrupt = fs::read(&object_path).unwrap();
    corrupt[0] ^= 1;
    fs::write(&object_path, &corrupt).unwrap();
    assert_eq!(corrupt.len(), archive.len());

    assert!(store.get_reusable(&request).unwrap().is_none());
    assert!(
        unrelated_dir.exists(),
        "recovery must preserve unrelated entries"
    );
    assert!(
        exact_dir.exists(),
        "recovery must not retire the producer entry"
    );
    assert!(
        object_path.exists(),
        "recovery must not retire its shared object"
    );
    assert!(store.get_reusable(&producer).unwrap().is_none());
    assert!(!store.contains_available(&producer).unwrap());
    assert!(unrelated_dir.exists());
}

#[test]
fn reusable_lookup_remains_a_miss_when_store_is_cold() {
    let temp = tempfile::tempdir().unwrap();
    let store = CargoArtifactStore::at(temp.path().join("cache"));

    assert!(store.get_reusable(&failure_key()).unwrap().is_none());
}

fn set_last_used(entry: &std::path::Path, seconds: u64) {
    use std::time::{Duration, UNIX_EPOCH};
    let file = fs::OpenOptions::new()
        .write(true)
        .open(entry.join(".last-used"))
        .unwrap();
    file.set_times(fs::FileTimes::new().set_modified(UNIX_EPOCH + Duration::from_secs(seconds)))
        .unwrap();
}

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
