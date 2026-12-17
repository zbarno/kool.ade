use super::{
    authorization_matches_current_direction, claimed_batch_work_status, planning_identity_matches,
};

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

#[test]
fn exhausted_repair_requires_policy_and_validated_direction_to_match_persisted_latest() {
    use crate::core::implementation::repair_checklist::tests::direction;

    let uid = "00000000-0000-4000-8000-000000000011";
    let current = direction("latest operator direction");
    assert!(authorization_matches_current_direction(
        uid,
        Some(uid),
        Some(&current),
        &current
    ));
    assert!(!authorization_matches_current_direction(
        uid,
        None,
        Some(&current),
        &current
    ));
    assert!(!authorization_matches_current_direction(
        uid,
        Some("00000000-0000-4000-8000-000000000099"),
        Some(&current),
        &current
    ));
    assert!(!authorization_matches_current_direction(
        uid,
        Some(uid),
        None,
        &current
    ));

    let mut prior_uid = current.clone();
    prior_uid.decision_uid = "00000000-0000-4000-8000-000000000099".into();
    assert!(!authorization_matches_current_direction(
        uid,
        Some(uid),
        Some(&prior_uid),
        &current
    ));

    let stale = direction("older operator direction");
    assert!(!authorization_matches_current_direction(
        uid,
        Some(uid),
        Some(&stale),
        &current
    ));
    let mut revoked = current.clone();
    revoked.status = crate::core::planning_work::TaskDecisionStatusV1::Revoked;
    assert!(!authorization_matches_current_direction(
        uid,
        Some(uid),
        Some(&revoked),
        &revoked
    ));
}
