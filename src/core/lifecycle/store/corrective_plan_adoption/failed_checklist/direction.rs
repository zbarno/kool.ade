use crate::{
    artifacts::planning_store::StoreError,
    core::{
        lifecycle::{ConsolidatedRepairAuthorizationV1, TaskRecord},
        planning_work::{
            self, TaskDecisionRecordV1, TaskDecisionSourceV1, TaskDecisionStatusV1, Work,
        },
    },
};

pub(super) fn validate_new_decision(
    decision: &TaskDecisionRecordV1,
    task: &TaskRecord,
    root: &Work,
    prior: &TaskDecisionRecordV1,
    authorization: &ConsolidatedRepairAuthorizationV1,
) -> Result<(), StoreError> {
    decision
        .validate()
        .map_err(|_| invalid("proposed direction is malformed"))?;
    let next_revision = root
        .record_revision
        .checked_add(1)
        .ok_or_else(|| invalid("TaskIntent owner revision is exhausted"))?;
    if decision.task_uid != task.task_uid
        || decision.task_intent_uid != root.uid
        || decision.task_intent_cycle_uid != root.task_intent_cycle_uid
        || decision.feature_uid != task.feature_uid
        || decision.task_spec_sha256 != task.task_spec_sha256.clone().unwrap_or_default()
        || decision.approved_plan_sha256 != task.approved_plan_sha256
        || decision.affected_requirement_ids != prior.affected_requirement_ids
        || decision.source != TaskDecisionSourceV1::ExplicitImplementationDirection
        || decision.authority != crate::core::lifecycle::GateActor::User
        || decision.status != TaskDecisionStatusV1::Active
        || decision.created_revision != next_revision
        || authorization.direction_revision != next_revision
    {
        return Err(invalid(
            "proposed direction does not match the current TaskIntent",
        ));
    }
    Ok(())
}

pub(super) fn validate_root_binding(
    root: &Work,
    task: &TaskRecord,
    decision: &TaskDecisionRecordV1,
) -> Result<(), StoreError> {
    if root.uid != decision.task_intent_uid
        || root.feature_uid.as_deref() != Some(task.feature_uid.as_str())
        || root.task_intent_cycle_uid != decision.task_intent_cycle_uid
        || task.planning_item_uid.as_deref().is_none()
    {
        return Err(invalid(
            "TaskIntent root, cycle, feature, or task binding changed",
        ));
    }
    Ok(())
}

pub(super) fn decision_bundle(
    root: &Work,
    task: &TaskRecord,
) -> Result<planning_work::ValidatedTaskDirections, StoreError> {
    planning_work::task_decision_bundle(
        &root.task_decisions,
        &task.task_uid,
        &root.uid,
        root.task_intent_cycle_uid.as_deref(),
        &task.feature_uid,
        task.task_spec_sha256.as_deref().unwrap_or_default(),
        &task.approved_plan_sha256,
    )
    .map_err(|_| invalid("TaskIntent directions are invalid"))?
    .ok_or_else(|| invalid("TaskIntent has no active direction"))
}

fn invalid(message: &str) -> StoreError {
    StoreError::MalformedState(message.to_owned())
}
