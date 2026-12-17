use crate::{
    artifacts::planning_store::{PlanningStore, StoreError},
    core::lifecycle::ConsolidatedRepairAuthorizationV1,
};

pub(super) fn validate_direction(
    store: &PlanningStore,
    task: &crate::core::lifecycle::TaskRecord,
    authorization: &ConsolidatedRepairAuthorizationV1,
) -> Result<(), StoreError> {
    use sha2::Digest as _;
    let work = crate::core::planning_work::load(store).map_err(|error| {
        StoreError::MalformedState(format!(
            "cannot validate durable repair direction: {error:#}"
        ))
    })?;
    let durable_direction = work.iter().find_map(|item| {
        item.task_decisions
            .iter()
            .find(|decision| decision.decision_uid == authorization.direction_decision_uid)
            .map(|decision| (item, decision))
    });
    let valid = durable_direction.is_some_and(|(owner, decision)| {
        decision.validate().is_ok()
            && owner.task_intent_root_uid() == Some(owner.uid.as_str())
            && decision.task_intent_uid == owner.uid
            && decision.task_intent_cycle_uid == owner.task_intent_cycle_uid
            && decision.task_uid == task.task_uid
            && decision.approved_plan_sha256 == task.approved_plan_sha256
            && decision.task_spec_sha256 == task.task_spec_sha256.clone().unwrap_or_default()
            && decision.affected_requirement_ids == task.approved_requirement_ids
            && decision.source_message_id == authorization.source_message_id
            && decision.source_context_sha256 == authorization.source_context_sha256
            && decision.created_revision == authorization.direction_revision
            && decision.created_at_unix_ms == authorization.direction_created_at_unix_ms
            && decision.authorization_receipt.subject_sha256 == authorization.direction_sha256
            && decision.status == crate::core::planning_work::TaskDecisionStatusV1::Active
            && decision.source
                == crate::core::planning_work::TaskDecisionSourceV1::ExplicitImplementationDirection
            && decision.authorization_receipt.recorded_at_unix_ms
                > task
                    .code_review
                    .as_ref()
                    .map(|receipt| receipt.recorded_at_unix_ms)
                    .unwrap_or(u64::MAX)
            && format!("{:x}", sha2::Sha256::digest(decision.text.as_bytes()))
                == authorization.direction_sha256
    });
    if valid {
        Ok(())
    } else {
        Err(StoreError::MalformedState(
            "consolidated repair approval requires a current durable user direction".into(),
        ))
    }
}
