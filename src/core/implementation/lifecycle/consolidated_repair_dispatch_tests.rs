use super::{claimed_batch_work_status, planning_identity_matches};

#[test]
fn repair_context_uses_planning_item_uid_when_lifecycle_uid_is_distinct() {
    let lifecycle_task_uid = "lifecycle-task-1";
    let planning_item_uid = "planning-item-1";
    assert_ne!(lifecycle_task_uid, planning_item_uid);
    assert!(planning_identity_matches(
        planning_item_uid,
        planning_item_uid,
        Some(planning_item_uid),
    ));
    assert!(!planning_identity_matches(
        planning_item_uid,
        lifecycle_task_uid,
        Some(planning_item_uid),
    ));
}

#[test]
fn exhausted_approved_batch_can_retry_needs_attention_without_reclaiming_approval() {
    use crate::core::planning_work::WorkStatus;

    assert!(claimed_batch_work_status(WorkStatus::InProgress));
    assert!(claimed_batch_work_status(WorkStatus::NeedsAttention));
    assert!(!claimed_batch_work_status(WorkStatus::Todo));
    assert!(!claimed_batch_work_status(WorkStatus::Done));
}
