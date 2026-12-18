use crate::{
    artifacts::planning_store::PlanningStore,
    core::{executable_workflow::WorkflowJournal, task_claim::ClaimRequest},
    persistence::{cancelled_work, telemetry::record::WorkflowChild},
};
use uuid::Uuid;

pub(super) fn assert_tombstones_block_settlement(
    store: &PlanningStore,
    scope: &WorkflowChild,
    claim: &ClaimRequest,
    task_cancellation_id: &str,
    journal: &WorkflowJournal<'_>,
    remote: Uuid,
    settle: impl Fn() -> Result<(), crate::core::task_claim::ClaimError>,
) {
    let planning_uid = scope.planning_uid.as_deref().unwrap();
    let lifecycle_task_uid = scope.child.to_string();
    let task_record = crate::core::lifecycle::LifecycleStore::new(store)
        .load_task(&lifecycle_task_uid)
        .unwrap();
    assert_eq!(
        task_record.planning_item_uid.as_deref(),
        Some(planning_uid),
        "the lifecycle task assignment binds this planning identity"
    );
    assert_ne!(lifecycle_task_uid, planning_uid);

    let mut cancelled = cancelled_work::load(store).unwrap();
    let planning_cancellation_id = cancelled_work::planning_id(planning_uid);
    assert_eq!(
        task_cancellation_id,
        cancelled_work::task_id_for_uid(planning_uid),
        "the regression must use the native task document cancellation identity"
    );
    let task_cancellation_id = task_cancellation_id.to_owned();
    let original_events = journal.read().unwrap().len();
    for cancellation_id in [&planning_cancellation_id, &task_cancellation_id] {
        cancelled.insert((*cancellation_id).clone());
        if cancellation_id == &task_cancellation_id {
            assert!(
                !cancelled.contains(&planning_cancellation_id),
                "the regression must use only the native child cancellation tombstone"
            );
        }
        let revision = store.revision().unwrap();
        let revision = cancelled_work::save_expected(store, &cancelled, &revision).unwrap();
        let error = settle().unwrap_err().to_string();
        assert!(
            error.contains("workflow child was cancelled"),
            "cancellation must be the rejecting authority: {error}"
        );
        let acquire_error = match claim.acquire() {
            Err(error) => error,
            Ok(_) => panic!("cancellation keeps the unresolved remote claim fence"),
        };
        let crate::core::task_claim::ClaimError::UnresolvedRemote {
            handle,
            workflow_child,
            ..
        } = acquire_error
        else {
            panic!("cancellation keeps the unresolved remote claim fence");
        };
        assert_eq!(handle.execution_id, remote.to_string());
        assert_eq!(
            workflow_child.as_deref(),
            Some(scope),
            "rejected settlement leaves the exact workflow proof marker intact"
        );
        assert_eq!(
            journal.read().unwrap().len(),
            original_events,
            "rejected cancellation must not append a settlement event"
        );
        cancelled.remove(cancellation_id);
        cancelled_work::save_expected(store, &cancelled, &revision).unwrap();
    }
}
