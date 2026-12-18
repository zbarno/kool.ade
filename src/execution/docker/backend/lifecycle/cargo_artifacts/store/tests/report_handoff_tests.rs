use super::*;

#[test]
fn validated_nextest_producer_handoff_is_doc_only_source_scoped_and_fails_closed() {
    use crate::execution::contract::ExecutionModeV1;

    let temp = tempfile::tempdir().unwrap();
    let store = CargoArtifactStore::at(temp.path().join("cache"));
    let mut producer = failure_key();
    producer.mode = ExecutionModeV1::Verification;
    producer.command =
        vec!["cargo +1.98.1 nextest run --locked --all-targets --no-fail-fast".into()];
    let mut doc = producer.clone();
    doc.command = vec!["cargo +1.98.1 test --locked --doc".into()];
    doc.source_sha256 = "post-report-source".into();
    let archive = small_archive(b"validated producer archive");
    store.put_pair(&producer, &archive).unwrap();
    assert!(store.get_reusable(&doc).unwrap().is_none());
    super::super::super::report_handoff::register(&store.root, &doc, &producer);

    let (restored, exact) = store.get_reusable(&doc).unwrap().unwrap();
    assert_eq!(restored, archive);
    assert!(!exact, "doc restore must be dependency-only");

    let mut changed_source = doc.clone();
    changed_source.source_sha256 = "different-source".into();
    assert!(store.get_reusable(&changed_source).unwrap().is_none());

    let producer_id = producer.id().unwrap();
    let producer_dir = store.root.join(producer_id);
    let header: Header =
        serde_json::from_slice(&fs::read(producer_dir.join("manifest.json")).unwrap()).unwrap();
    let archive_path = store.archive_path(&producer_dir, &header).unwrap();
    fs::write(archive_path, b"corrupt").unwrap();
    assert!(store.get_reusable(&doc).unwrap().is_none());
}
