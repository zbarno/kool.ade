use super::{append_retry_claim_once, retry_claim_receipt_id};
use crate::project_runtime::{
    ProjectRuntimeStore, RuntimeOperation, RuntimeReceiptState, RuntimeReceiptV1,
};

#[test]
fn retry_claim_id_is_stable_and_bound_to_the_failed_receipt() {
    let failed = uuid::Uuid::new_v4().hyphenated().to_string();
    let other = uuid::Uuid::new_v4().hyphenated().to_string();
    let first = retry_claim_receipt_id(&failed).unwrap();
    assert_eq!(first, retry_claim_receipt_id(&failed).unwrap());
    assert_ne!(first, retry_claim_receipt_id(&other).unwrap());
}

#[test]
fn concurrent_retry_claim_appends_have_one_winner_and_leave_its_claim_running() {
    let root = tempfile::tempdir().unwrap();
    let planning = crate::artifacts::planning_store::PlanningStore::new(
        uuid::Uuid::new_v4(),
        root.path(),
        crate::artifacts::planning_store::StoreMode::ManagedLocal,
    );
    let claim = RuntimeReceiptV1 {
        schema_version: 1,
        receipt_id: retry_claim_receipt_id(&uuid::Uuid::new_v4().hyphenated().to_string()).unwrap(),
        operation: RuntimeOperation::Test,
        task_id: "task-1".into(),
        target_id: "target-1".into(),
        source_sha: "a".repeat(40),
        recipe_id: Some("test-v1".into()),
        state: RuntimeReceiptState::Running,
        exit_code: None,
        artifact_hashes: Default::default(),
        prepared_dependency_ids: Vec::new(),
        log_reference: None,
        observed_at_unix_ms: 1,
    };
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
    let workers = (0..2)
        .map(|_| {
            let planning = planning.clone();
            let claim = claim.clone();
            let barrier = std::sync::Arc::clone(&barrier);
            std::thread::spawn(move || {
                let store = ProjectRuntimeStore::new(&planning);
                barrier.wait();
                append_retry_claim_once(&store, &claim).unwrap()
            })
        })
        .collect::<Vec<_>>();
    let outcomes = workers
        .into_iter()
        .map(|worker| worker.join().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(outcomes.iter().filter(|created| **created).count(), 1);
    assert_eq!(outcomes.iter().filter(|created| !**created).count(), 1);
    let receipts = ProjectRuntimeStore::new(&planning)
        .receipts_for_task("task-1")
        .unwrap();
    assert_eq!(receipts.len(), 1);
    assert_eq!(receipts[0].state, RuntimeReceiptState::Running);
}
