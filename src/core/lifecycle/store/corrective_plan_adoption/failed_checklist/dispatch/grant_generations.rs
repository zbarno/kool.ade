use crate::{
    artifacts::planning_store::{PlanningStore, StoreError},
    core::{
        lifecycle::{ConsolidatedRepairAuthorizationV1, TaskRecord},
        planning_work::{TaskDecisionStatusV1, Work},
    },
};

pub(in crate::core::lifecycle::store::corrective_plan_adoption::failed_checklist) fn validate_grant_generations(
    store: &PlanningStore,
    work: &[Work],
    task: &TaskRecord,
    grants: &[&ConsolidatedRepairAuthorizationV1],
    include_original_grant: bool,
) -> Result<(), StoreError> {
    let immutable_owner =
        crate::core::lifecycle::plan_snapshot::workflow_task_intent(store, &task.feature_uid)
            .map_err(|_| invalid("immutable TaskIntent owner is unavailable"))?;
    let immutable_owner = immutable_owner.map(|owner| owner.to_string());
    validate_grant_generations_for_owner(
        work,
        task,
        grants,
        immutable_owner.as_deref(),
        include_original_grant,
    )
}

pub(in crate::core::lifecycle::store::corrective_plan_adoption::failed_checklist) fn validate_grant_generations_for_owner(
    work: &[Work],
    task: &TaskRecord,
    grants: &[&ConsolidatedRepairAuthorizationV1],
    immutable_owner: Option<&str>,
    include_original_grant: bool,
) -> Result<(), StoreError> {
    let expected_generations = if include_original_grant { 4 } else { 3 };
    if grants.len() != expected_generations {
        return Err(invalid(
            "failed-checklist grant ancestry has an unexpected generation count",
        ));
    }
    if grants.iter().enumerate().any(|(index, grant)| {
        grants[..index].iter().any(|prior| {
            prior.direction_decision_uid == grant.direction_decision_uid || *prior == *grant
        })
    }) {
        return Err(invalid("corrective grant generations are not distinct"));
    }

    let mut shared_scope: Option<GrantGenerationScope> = None;
    for grant in grants {
        let scope = validate_decision_grant(work, task, &grant.direction_decision_uid, grant)?;
        if shared_scope.as_ref().is_some_and(|prior| prior != &scope) {
            return Err(invalid(
                "corrective grant generations do not share one TaskIntent root and cycle",
            ));
        }
        shared_scope = Some(scope);
    }
    if immutable_owner.is_some_and(|owner| {
        shared_scope
            .as_ref()
            .is_none_or(|scope| owner != scope.root_uid.as_str())
    }) {
        return Err(invalid(
            "corrective grant generations do not match the immutable TaskIntent owner",
        ));
    }
    Ok(())
}

fn validate_decision_grant(
    work: &[Work],
    task: &TaskRecord,
    decision_uid: &str,
    grant: &ConsolidatedRepairAuthorizationV1,
) -> Result<GrantGenerationScope, StoreError> {
    let decisions = work
        .iter()
        .flat_map(|item| item.task_decisions.iter())
        .filter(|decision| decision.decision_uid == decision_uid)
        .collect::<Vec<_>>();
    if decisions.len() != 1 {
        return Err(invalid(
            "prior corrective direction is missing or ambiguous",
        ));
    }
    let decision = decisions[0];
    let roots = work
        .iter()
        .filter(|item| {
            item.uid == decision.task_intent_uid
                && item.parent_uid.is_none()
                && item.kind.starts_task_intent()
                && item.task_intent_root_uid() == Some(item.uid.as_str())
        })
        .collect::<Vec<_>>();
    if roots.len() != 1
        || decision.status != TaskDecisionStatusV1::Active
        || grant.direction_decision_uid != decision_uid
    {
        return Err(invalid(
            "prior corrective direction is not a unique active root decision",
        ));
    }
    let root = roots[0];
    if root.feature_uid.as_deref() != Some(task.feature_uid.as_str())
        || !root
            .task_decisions
            .iter()
            .any(|candidate| candidate == decision)
        || !crate::core::lifecycle::prior_grant_decision_matches(
            decision,
            grant,
            &crate::core::lifecycle::PriorGrantDecisionScope {
                task_uid: &task.task_uid,
                intent_uid: &root.uid,
                intent_cycle_uid: root.task_intent_cycle_uid.as_deref(),
                feature_uid: &task.feature_uid,
                task_spec_sha256: task.task_spec_sha256.as_deref().unwrap_or_default(),
                approved_plan_sha256: &task.approved_plan_sha256,
            },
        )
    {
        return Err(invalid(
            "prior corrective direction does not match its grant",
        ));
    }
    Ok(GrantGenerationScope {
        root_uid: root.uid.clone(),
        cycle_uid: root.task_intent_cycle_uid.clone(),
    })
}

#[derive(PartialEq, Eq)]
struct GrantGenerationScope {
    root_uid: String,
    cycle_uid: Option<String>,
}

fn invalid(message: &str) -> StoreError {
    StoreError::MalformedState(message.to_owned())
}
