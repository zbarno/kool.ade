use super::*;
#[path = "workspace_tests/seat_derivation.rs"]
mod seat_derivation;

#[test]
fn plan_confirmation_with_task_intent_root_is_dispatched_as_scoped_task() {
    let root_uid = uuid::Uuid::new_v4().to_string();
    let mut confirmation = crate::core::planning_work::Work::new(
        "plan-confirmation:fixture".into(),
        "Confirm plan".into(),
        "Review the linked feature".into(),
        "Plan confirmation".into(),
    );
    confirmation.kind = crate::core::planning_work::WorkKind::PlanConfirmation;
    confirmation.parent_uid = Some(root_uid.clone());
    confirmation.task_intent_uid = Some(root_uid);

    assert_eq!(
        super::workspace::scoped_task_key(Some(&confirmation), &confirmation.key),
        Some(confirmation.key.clone())
    );
}
