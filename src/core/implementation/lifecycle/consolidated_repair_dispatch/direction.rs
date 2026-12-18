pub(super) fn claimed_batch_work_status(status: crate::core::planning_work::WorkStatus) -> bool {
    matches!(
        status,
        crate::core::planning_work::WorkStatus::InProgress
            | crate::core::planning_work::WorkStatus::NeedsAttention
    )
}

pub(super) fn planning_identity_matches(
    planning_item_uid: &str,
    context_task_uid: &str,
    state_task_uid: Option<&str>,
) -> bool {
    context_task_uid == planning_item_uid && state_task_uid == Some(planning_item_uid)
}

pub(super) fn authorization_matches_current_direction(
    authorization_uid: &str,
    policy_latest_uid: Option<&str>,
    validated_direction: Option<&crate::core::planning_work::TaskDecisionRecordV1>,
    stored_latest_direction: &crate::core::planning_work::TaskDecisionRecordV1,
) -> bool {
    let Some(validated_direction) = validated_direction else {
        return false;
    };
    policy_latest_uid == Some(authorization_uid)
        && validated_direction.decision_uid == authorization_uid
        && validated_direction.status == crate::core::planning_work::TaskDecisionStatusV1::Active
        && validated_direction.validate().is_ok()
        && stored_latest_direction.validate().is_ok()
        && stored_latest_direction.status
            == crate::core::planning_work::TaskDecisionStatusV1::Active
        && stored_latest_direction.decision_uid == authorization_uid
        && validated_direction == stored_latest_direction
}

pub(super) fn unique_owner_for_decision<'a>(
    work: &'a [crate::core::planning_work::Work],
    task_uid: &str,
    feature_uid: &str,
    decision_uid: &str,
) -> Option<(
    &'a crate::core::planning_work::Work,
    &'a crate::core::planning_work::TaskDecisionRecordV1,
)> {
    let mut decisions = work
        .iter()
        .flat_map(|item| item.task_decisions.iter())
        .filter(|decision| decision.decision_uid == decision_uid);
    let decision = decisions.next()?;
    if decisions.next().is_some() || decision.task_uid != task_uid {
        return None;
    }
    let mut roots = work.iter().filter(|item| {
        item.uid == decision.task_intent_uid
            && item.parent_uid.is_none()
            && item.kind.starts_task_intent()
            && item.task_intent_root_uid() == Some(item.uid.as_str())
            && item
                .task_decisions
                .iter()
                .any(|candidate| candidate == decision)
    });
    let root = roots.next()?;
    if roots.next().is_some()
        || root.task_intent_cycle_uid != decision.task_intent_cycle_uid
        || root
            .feature_uid
            .as_deref()
            .is_some_and(|owner_feature_uid| owner_feature_uid != feature_uid)
    {
        return None;
    }
    Some((root, decision))
}

pub(super) fn workflow_task_intent_matches(
    store: &crate::artifacts::planning_store::PlanningStore,
    task: &crate::core::lifecycle::TaskRecord,
    root_uid: &str,
) -> anyhow::Result<bool> {
    Ok(
        crate::core::lifecycle::plan_snapshot::workflow_task_intent(store, &task.feature_uid)
            .map_err(anyhow::Error::msg)?
            .is_none_or(|owner| owner.to_string() == root_uid),
    )
}

pub(super) fn corrective_prior_decision_matches(
    work: &[crate::core::planning_work::Work],
    task: &crate::core::lifecycle::TaskRecord,
    root: &crate::core::planning_work::Work,
    authorization: &crate::core::lifecycle::ConsolidatedRepairAuthorizationV1,
) -> bool {
    let Some(anchor) = authorization.corrective_plan.as_ref() else {
        return task.corrective_plan.is_none();
    };
    if root.feature_uid.as_deref() != Some(task.feature_uid.as_str()) {
        return false;
    }
    let Some(plan) = task.corrective_plan.as_ref() else {
        return false;
    };
    use sha2::Digest as _;
    let prior_grant_hash = serde_json::to_vec(&plan.prior_grant)
        .ok()
        .map(|bytes| format!("{:x}", sha2::Sha256::digest(bytes)));
    if prior_grant_hash.as_deref() != Some(anchor.prior_grant_sha256.as_str())
        || plan.prior_grant.direction_decision_uid != anchor.prior_grant_decision_uid
    {
        return false;
    }
    let mut matches = work
        .iter()
        .flat_map(|item| item.task_decisions.iter())
        .filter(|decision| decision.decision_uid == anchor.prior_grant_decision_uid);
    let Some(prior) = matches.next() else {
        return false;
    };
    matches.next().is_none()
        && root.task_decisions.iter().any(|decision| decision == prior)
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
        )
}
