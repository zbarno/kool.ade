mod current_direction;
#[cfg(test)]
mod tests;

use crate::{
    artifacts::planning_store::{PlanningStore, RecordRevisionCheck, StoreError, paths},
    core::{
        lifecycle::{ConsolidatedRepairAuthorizationV1, CorrectivePlanV1, TaskRecord},
        planning_work,
    },
};

pub(super) fn validate_direction(
    store: &PlanningStore,
    task: &TaskRecord,
    authorization: &ConsolidatedRepairAuthorizationV1,
) -> Result<(), StoreError> {
    current_direction::load(store, task, authorization).map(|_| ())
}

pub(super) fn validate_corrective_plan(
    store: &PlanningStore,
    task: &TaskRecord,
    authorization: &ConsolidatedRepairAuthorizationV1,
    plan: &CorrectivePlanV1,
) -> Result<(), StoreError> {
    let direction = current_direction::load(store, task, authorization)?;
    validate_plan_for_direction(task, authorization, plan, &direction)
}

pub(super) fn validate_corrective_plan_in_work(
    store: &PlanningStore,
    task: &TaskRecord,
    authorization: &ConsolidatedRepairAuthorizationV1,
    plan: &CorrectivePlanV1,
    work: &[planning_work::Work],
) -> Result<(), StoreError> {
    let direction = current_direction::load_from_work(store, task, authorization, work)?;
    validate_plan_for_direction(task, authorization, plan, &direction)
}

/// Fence grant-consuming lifecycle writes against the exact durable TaskIntent
/// owner whose direction authorized the corrective plan.
pub(super) fn corrective_owner_revision_check(
    store: &PlanningStore,
    task: &TaskRecord,
    authorization: &ConsolidatedRepairAuthorizationV1,
) -> Result<RecordRevisionCheck, StoreError> {
    let work = planning_work::load(store).map_err(|error| {
        StoreError::MalformedState(format!(
            "cannot validate durable repair direction: {error:#}"
        ))
    })?;
    let direction = current_direction::load_from_work(store, task, authorization, &work)?;
    let mut owners = work.iter().filter(|item| {
        item.uid == direction.task_intent_uid
            && item.parent_uid.is_none()
            && item.kind.starts_task_intent()
            && item.task_intent_root_uid() == Some(item.uid.as_str())
    });
    let root = owners.next().ok_or_else(|| {
        StoreError::MalformedState("consolidated repair TaskIntent owner is missing".into())
    })?;
    if owners.next().is_some() {
        return Err(StoreError::MalformedState(
            "consolidated repair TaskIntent owner is ambiguous".into(),
        ));
    }
    Ok(RecordRevisionCheck {
        path: format!("{}/{}.json", paths::WORK_RECORDS, root.uid),
        expected_revision: root.record_revision,
    })
}

fn validate_plan_for_direction(
    task: &TaskRecord,
    authorization: &ConsolidatedRepairAuthorizationV1,
    plan: &CorrectivePlanV1,
    direction: &planning_work::TaskDecisionRecordV1,
) -> Result<(), StoreError> {
    let parsed = crate::core::lifecycle::CorrectivePlanItemV1::parse_direction(
        &direction.decision_uid,
        &direction.text,
    )
    .map_err(|error| {
        StoreError::MalformedState(format!(
            "durable corrective checklist is invalid: {error:#}"
        ))
    })?;
    if direction.source_message_id == plan.source_message_id
        && direction.source_context_sha256 == plan.source_context_sha256
        && direction.authorization_receipt.subject_sha256 == plan.direction_sha256
        && plan.items == parsed
        && plan.decision_uid == authorization.direction_decision_uid
        && plan.task_spec_sha256 == task.task_spec_sha256.clone().unwrap_or_default()
        && plan.approved_plan_sha256 == task.approved_plan_sha256
        && authorization.task_uid == task.task_uid
        && authorization.approved_plan_sha256 == task.approved_plan_sha256
    {
        Ok(())
    } else {
        Err(StoreError::MalformedState(
            "corrective plan must exactly match the current durable operator checklist and task"
                .into(),
        ))
    }
}
