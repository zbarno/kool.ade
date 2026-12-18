use crate::artifacts::planning_store::{PlanningStore, StoreMode};

/// Production boundary: immutable probe receipts use `atomic_create` in the
/// PlanningStore while ordinary documents share its board revision. A helper
/// test cannot prove the store's revision walk and create semantics agree.
/// Local temporary files only; no services; low setup cost.
#[test]
fn creating_probe_receipt_preserves_board_revision_and_document_writes_advance_it() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("planning");
    std::fs::create_dir_all(&root).unwrap();
    let store = PlanningStore::new(uuid::Uuid::new_v4(), &root, StoreMode::ManagedLocal);
    store
        .atomic_write("planning/spec.md", b"synthetic planning document")
        .unwrap();
    let initial_revision = store.revision().unwrap();
    let receipt_path = "state/probe-receipts/synthetic-run.json";
    let receipt = br#"{"uid":"synthetic-run","result":"passed"}"#;

    store.atomic_create(receipt_path, receipt).unwrap();

    assert_eq!(store.revision().unwrap(), initial_revision);
    assert!(store.atomic_create(receipt_path, b"replacement").is_err());
    assert_eq!(store.read(receipt_path).unwrap(), receipt);

    store
        .atomic_write("planning/spec.md", b"updated synthetic planning document")
        .unwrap();
    assert_ne!(store.revision().unwrap(), initial_revision);
}
