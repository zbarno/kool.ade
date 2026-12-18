use crate::{
    artifacts::planning_store::{PlanningStore, StoreError},
    core::{
        lifecycle::{ConsolidatedRepairAuthorizationV1, TaskRecord},
        planning_work::{self, TaskDecisionRecordV1, Work},
    },
};

pub(super) fn load(
    store: &PlanningStore,
    task: &TaskRecord,
    authorization: &ConsolidatedRepairAuthorizationV1,
) -> Result<TaskDecisionRecordV1, StoreError> {
    let work = planning_work::load(store).map_err(|error| {
        StoreError::MalformedState(format!(
            "cannot validate durable repair direction: {error:#}"
        ))
    })?;
    load_from_work(store, task, authorization, &work)
}

pub(super) fn load_from_work(
    store: &PlanningStore,
    task: &TaskRecord,
    authorization: &ConsolidatedRepairAuthorizationV1,
    work: &[Work],
) -> Result<TaskDecisionRecordV1, StoreError> {
    let matches = decisions(work, &authorization.direction_decision_uid);
    if matches.len() != 1 {
        return Err(invalid_direction());
    }
    let decision = matches[0];
    let root = unique_root(work, &decision.task_intent_uid)?;
    cross_check_task_goal(store, task, root)?;
    let task_spec_sha256 = task
        .task_spec_sha256
        .as_deref()
        .ok_or_else(invalid_direction)?;

    if decision.task_uid != task.task_uid
        || decision.task_intent_uid != root.uid
        || decision.task_intent_cycle_uid != root.task_intent_cycle_uid
        || root
            .feature_uid
            .as_deref()
            .is_some_and(|feature_uid| feature_uid != task.feature_uid)
    {
        return Err(invalid_direction());
    }
    let bundle = planning_work::task_decision_bundle(
        &root.task_decisions,
        &task.task_uid,
        &root.uid,
        root.task_intent_cycle_uid.as_deref(),
        &task.feature_uid,
        task_spec_sha256,
        &task.approved_plan_sha256,
    )
    .map_err(|_| invalid_direction())?
    .ok_or_else(invalid_direction)?;
    reject_revision_ambiguity(&root.task_decisions, &task.task_uid)?;
    if bundle.latest_decision_uid != authorization.direction_decision_uid {
        return Err(invalid_direction());
    }

    let direction = bundle.latest_direction;
    let valid = direction.decision_uid == authorization.direction_decision_uid
        && direction.task_uid == task.task_uid
        && direction.task_intent_uid == root.uid
        && direction.task_intent_cycle_uid == root.task_intent_cycle_uid
        && direction.feature_uid == task.feature_uid
        && direction.task_spec_sha256 == task_spec_sha256
        && direction.approved_plan_sha256 == task.approved_plan_sha256
        && direction.affected_requirement_ids == task.approved_requirement_ids
        && direction.source_message_id == authorization.source_message_id
        && direction.source_context_sha256 == authorization.source_context_sha256
        && direction.created_revision == authorization.direction_revision
        && direction.created_at_unix_ms == authorization.direction_created_at_unix_ms
        && direction.authorization_receipt.subject_sha256 == authorization.direction_sha256
        && direction.status == planning_work::TaskDecisionStatusV1::Active
        && direction.source == planning_work::TaskDecisionSourceV1::ExplicitImplementationDirection
        && direction.created_at_unix_ms
            > task
                .code_review
                .as_ref()
                .map(|receipt| receipt.recorded_at_unix_ms)
                .unwrap_or(u64::MAX);
    if !valid || !prior_grant_matches(work, task, root, authorization)? {
        return Err(invalid_direction());
    }
    crate::core::implementation::repair_checklist::preflight_source_change_markers(&direction.text)
        .map_err(|error| {
            StoreError::MalformedState(format!(
                "durable repair source-change direction is invalid: {error:#}"
            ))
        })?;
    Ok(direction)
}

fn decisions<'a>(work: &'a [Work], decision_uid: &str) -> Vec<&'a TaskDecisionRecordV1> {
    work.iter()
        .flat_map(|item| item.task_decisions.iter())
        .filter(|decision| decision.decision_uid == decision_uid)
        .collect()
}

fn unique_root<'a>(work: &'a [Work], owner_uid: &str) -> Result<&'a Work, StoreError> {
    let mut roots = work.iter().filter(|item| {
        item.uid == owner_uid
            && item.parent_uid.is_none()
            && item.kind.starts_task_intent()
            && item.task_intent_root_uid() == Some(item.uid.as_str())
    });
    let root = roots.next().ok_or_else(invalid_direction)?;
    if roots.next().is_some() {
        return Err(invalid_direction());
    }
    Ok(root)
}

fn cross_check_task_goal(
    store: &PlanningStore,
    task: &TaskRecord,
    root: &Work,
) -> Result<(), StoreError> {
    let immutable_owner =
        crate::core::lifecycle::plan_snapshot::workflow_task_intent(store, &task.feature_uid)
            .map_err(|error| {
                StoreError::MalformedState(format!(
                    "cannot validate immutable TaskIntent owner: {error}"
                ))
            })?;
    if immutable_owner.is_some_and(|owner| owner.to_string() != root.uid) {
        return Err(invalid_direction());
    }
    Ok(())
}

fn reject_revision_ambiguity(
    decisions: &[TaskDecisionRecordV1],
    task_uid: &str,
) -> Result<(), StoreError> {
    let active = decisions
        .iter()
        .filter(|decision| {
            decision.task_uid == task_uid
                && decision.status == planning_work::TaskDecisionStatusV1::Active
        })
        .collect::<Vec<_>>();
    if active.iter().enumerate().any(|(index, decision)| {
        active[..index]
            .iter()
            .any(|prior| prior.created_revision == decision.created_revision)
    }) {
        return Err(invalid_direction());
    }
    Ok(())
}

fn prior_grant_matches(
    work: &[Work],
    task: &TaskRecord,
    root: &Work,
    authorization: &ConsolidatedRepairAuthorizationV1,
) -> Result<bool, StoreError> {
    if authorization.corrective_plan.is_none() {
        return Ok(true);
    }
    let Some(prior) = task.consolidated_repair.as_ref() else {
        return Ok(false);
    };
    let Some(anchor) = authorization.corrective_plan.as_ref() else {
        return Ok(false);
    };
    if root.feature_uid.as_deref() != Some(task.feature_uid.as_str()) {
        return Ok(false);
    }
    if task.corrective_plan.is_some()
        && task.consolidated_repair.as_ref().is_some_and(|current| {
            current.direction_decision_uid == authorization.direction_decision_uid
        })
    {
        let Some(plan) = task.corrective_plan.as_ref() else {
            return Ok(false);
        };
        let prior_matches = decisions(work, &anchor.prior_grant_decision_uid);
        if prior_matches.len() != 1 {
            return Ok(false);
        }
        let prior = prior_matches[0];
        use sha2::Digest as _;
        let prior_hash = serde_json::to_vec(&plan.prior_grant)
            .ok()
            .map(|bytes| format!("{:x}", sha2::Sha256::digest(bytes)));
        return Ok(root
            .task_decisions
            .iter()
            .any(|candidate| candidate == prior)
            && anchor.prior_grant_decision_uid == plan.prior_grant.direction_decision_uid
            && prior_hash.as_deref() == Some(anchor.prior_grant_sha256.as_str())
            && crate::core::lifecycle::prior_grant_decision_matches(
                prior,
                &plan.prior_grant,
                &crate::core::lifecycle::PriorGrantDecisionScope {
                    task_uid: &task.task_uid,
                    intent_uid: &root.uid,
                    intent_cycle_uid: root.task_intent_cycle_uid.as_deref(),
                    feature_uid: &task.feature_uid,
                    task_spec_sha256: task.task_spec_sha256.as_deref().unwrap_or_default(),
                    approved_plan_sha256: &task.approved_plan_sha256,
                },
            ));
    }
    let prior_matches = decisions(work, &prior.direction_decision_uid);
    if prior_matches.len() != 1 {
        return Ok(false);
    }
    let decision = prior_matches[0];
    use sha2::Digest as _;
    let prior_hash = serde_json::to_vec(prior)
        .ok()
        .map(|bytes| format!("{:x}", sha2::Sha256::digest(bytes)));
    Ok(root
        .task_decisions
        .iter()
        .any(|candidate| candidate == decision)
        && anchor.prior_grant_decision_uid == prior.direction_decision_uid
        && prior_hash.as_deref() == Some(anchor.prior_grant_sha256.as_str())
        && crate::core::lifecycle::prior_grant_decision_matches(
            decision,
            prior,
            &crate::core::lifecycle::PriorGrantDecisionScope {
                task_uid: &task.task_uid,
                intent_uid: &root.uid,
                intent_cycle_uid: root.task_intent_cycle_uid.as_deref(),
                feature_uid: &task.feature_uid,
                task_spec_sha256: task.task_spec_sha256.as_deref().unwrap_or_default(),
                approved_plan_sha256: &task.approved_plan_sha256,
            },
        ))
}

fn invalid_direction() -> StoreError {
    StoreError::MalformedState(
        "consolidated repair approval requires a current unique durable user direction".into(),
    )
}
