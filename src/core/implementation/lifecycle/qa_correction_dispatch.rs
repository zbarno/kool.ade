use super::*;
mod interrupted_workspace;
mod verified_handoff;
pub(in crate::core::implementation) use interrupted_workspace::record_failed_workspace;
pub(super) use verified_handoff::{VerifiedHandoffContext, reconcile_verified_handoff};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum QaCorrectionStage {
    Author,
    ReviewerRecovery,
}

/// Persisted lifecycle phase and authorization drive recovery across transient runner statuses.
pub(super) fn stage(
    task: &crate::core::lifecycle::TaskRecord,
    _implementation_status: ImplementationStatus,
) -> Option<QaCorrectionStage> {
    stage_for(
        task.phase,
        task.qa_correction_authorization.is_some(),
        _implementation_status,
    )
}

fn stage_for(
    phase: crate::core::lifecycle::TaskPhase,
    has_authorization: bool,
    _implementation_status: ImplementationStatus,
) -> Option<QaCorrectionStage> {
    if !has_authorization {
        return None;
    }
    match phase {
        crate::core::lifecycle::TaskPhase::Running => Some(QaCorrectionStage::Author),
        crate::core::lifecycle::TaskPhase::AwaitingReview
        | crate::core::lifecycle::TaskPhase::ReReview => Some(QaCorrectionStage::ReviewerRecovery),
        _ => None,
    }
}

fn planning_identity_matches(
    lifecycle_planning_item_uid: Option<&str>,
    implementation_task_uid: Option<&str>,
) -> bool {
    lifecycle_planning_item_uid.is_some() && lifecycle_planning_item_uid == implementation_task_uid
}

fn current_direction_matches(
    authorization: &crate::core::lifecycle::QaCorrectionAuthorizationV1,
    task_uid: &str,
    approved_plan_sha256: &str,
    latest_uid: &str,
    direction: &crate::core::planning_work::TaskDecisionRecordV1,
) -> bool {
    direction.validate().is_ok()
        && direction.status == crate::core::planning_work::TaskDecisionStatusV1::Active
        && direction.source
            == crate::core::planning_work::TaskDecisionSourceV1::ExplicitImplementationDirection
        && direction.decision_uid == authorization.operator_decision_uid
        && direction.decision_uid == latest_uid
        && direction.task_uid == task_uid
        && direction.approved_plan_sha256 == approved_plan_sha256
        && direction.source_message_id == authorization.operator_message_id
        && direction.created_at_unix_ms == authorization.operator_created_at_unix_ms
        && direction.source_context_sha256 == authorization.operator_source_context_sha256
        && direction.authorization_receipt.subject_sha256 == authorization.direction_sha256
}

fn review_candidate_is_fresh(
    authorization: &crate::core::lifecycle::QaCorrectionAuthorizationV1,
    task: &crate::core::lifecycle::TaskRecord,
    state: &Implementation,
    actual_head: &str,
) -> bool {
    verified_review_binding_matches(VerifiedReviewBinding {
        authorized_head: &authorization.reviewed_head_sha,
        authorized_diff: &authorization.reviewed_diff_sha256,
        task_diff: task.implementation_sha256.as_deref(),
        reviewed_head: task.reviewed_code_head_sha.as_deref(),
        reviewed_subject: task.reviewed_code_subject_sha256.as_deref(),
        has_review: task.code_review.is_some(),
        verified_head: state.verified_head.as_deref(),
        actual_head,
    })
}

struct VerifiedReviewBinding<'a> {
    authorized_head: &'a str,
    authorized_diff: &'a str,
    task_diff: Option<&'a str>,
    reviewed_head: Option<&'a str>,
    reviewed_subject: Option<&'a str>,
    has_review: bool,
    verified_head: Option<&'a str>,
    actual_head: &'a str,
}

fn verified_review_binding_matches(binding: VerifiedReviewBinding<'_>) -> bool {
    binding
        .task_diff
        .is_some_and(|diff| diff != binding.authorized_diff)
        && binding.reviewed_head.is_none()
        && binding.reviewed_subject.is_none()
        && !binding.has_review
        && binding
            .verified_head
            .is_some_and(|head| head != binding.authorized_head && head == binding.actual_head)
}

// Keep the approved lifecycle evidence and checkout inputs explicit at this
// authorization boundary instead of hiding them in a broader context object.
#[allow(clippy::too_many_arguments)]
pub(super) fn validate_author(
    planning_store: &PlanningStore,
    dir: &Path,
    repository_cache: &Path,
    state: &Implementation,
    task: &crate::core::lifecycle::TaskRecord,
    policy_latest_uid: Option<&str>,
    validated_direction: Option<&crate::core::planning_work::TaskDecisionRecordV1>,
    runner: &Runner,
) -> anyhow::Result<()> {
    let authorization = validate_bindings(
        planning_store,
        repository_cache,
        state,
        task,
        policy_latest_uid,
        validated_direction,
    )?;
    anyhow::ensure!(
        task.phase == crate::core::lifecycle::TaskPhase::Running
            && task.implementation_sha256.as_deref()
                == Some(authorization.reviewed_diff_sha256.as_str())
            && task.reviewed_code_head_sha.as_deref()
                == Some(authorization.reviewed_head_sha.as_str())
            && task.reviewed_code_subject_sha256.as_deref()
                == Some(authorization.review_subject_sha256.as_str())
            && state.verified_head.as_deref() == Some(authorization.reviewed_head_sha.as_str()),
        "QA author correction no longer matches its approved lifecycle candidate"
    );
    validate_task_checkout(state, runner)?;
    anyhow::ensure!(
        runner.git(&state.task_repository, &["rev-parse", "HEAD"])?
            == authorization.reviewed_head_sha,
        "QA author correction checkout changed head after approval"
    );
    interrupted_workspace::validate_resume_work(dir, state, authorization, runner)?;
    Ok(())
}

pub(super) fn validate_reviewer_recovery(
    planning_store: &PlanningStore,
    repository_cache: &Path,
    state: &Implementation,
    task: &crate::core::lifecycle::TaskRecord,
    policy_latest_uid: Option<&str>,
    validated_direction: Option<&crate::core::planning_work::TaskDecisionRecordV1>,
    runner: &Runner,
) -> anyhow::Result<String> {
    validate_bindings(
        planning_store,
        repository_cache,
        state,
        task,
        policy_latest_uid,
        validated_direction,
    )?;
    anyhow::ensure!(
        matches!(
            task.phase,
            crate::core::lifecycle::TaskPhase::AwaitingReview
                | crate::core::lifecycle::TaskPhase::ReReview
        ),
        "QA reviewer recovery is not in a review phase"
    );
    validate_task_checkout(state, runner)?;
    let actual_head = runner.git(&state.task_repository, &["rev-parse", "HEAD"])?;
    let authorization = task
        .qa_correction_authorization
        .as_ref()
        .expect("validated authorization");
    anyhow::ensure!(
        review_candidate_is_fresh(authorization, task, state, &actual_head),
        "QA reviewer recovery has no changed, verified correction candidate"
    );
    Ok(actual_head)
}

pub(super) fn validate_bindings<'a>(
    planning_store: &PlanningStore,
    repository_cache: &Path,
    state: &Implementation,
    task: &'a crate::core::lifecycle::TaskRecord,
    policy_latest_uid: Option<&str>,
    validated_direction: Option<&crate::core::planning_work::TaskDecisionRecordV1>,
) -> anyhow::Result<&'a crate::core::lifecycle::QaCorrectionAuthorizationV1> {
    let authorization = task
        .qa_correction_authorization
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("QA correction authorization is missing"))?;
    anyhow::ensure!(
        task.task_uid == authorization.task_uid
            && planning_identity_matches(
                task.planning_item_uid.as_deref(),
                state.task_uid.as_deref(),
            )
            && task.approved_plan_sha256 == authorization.approved_plan_sha256
            && super::super::code_review::task_spec_matches_state(task, state)?
            && state.manager_repair_context.is_none()
            && task.review_history.iter().any(|receipt| {
                receipt.receipt_uid == authorization.review_receipt_uid
                    && receipt.decision == crate::core::lifecycle::GateDecision::Approved
                    && receipt.subject_sha256 == authorization.reviewed_diff_sha256
            }),
        "QA correction authorization no longer matches its lifecycle task, plan, or prior approval"
    );
    let expected_cache = state
        .repository_cache
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!("Saved repository cache path is missing"))?;
    anyhow::ensure!(
        expected_cache.canonicalize()? == repository_cache.canonicalize()?
            && state.task_repository_ready
            && state.task_repository.canonicalize()? != repository_cache.canonicalize()?,
        "QA correction workspace does not match the saved task checkout"
    );

    let latest_uid = policy_latest_uid
        .ok_or_else(|| anyhow::anyhow!("QA correction has no current authorized task decision"))?;
    let validated_direction = validated_direction.ok_or_else(|| {
        anyhow::anyhow!("QA correction has no application-validated task decision")
    })?;
    let work = crate::core::planning_work::load(planning_store)?;
    let mut roots = work.iter().filter(|item| {
        item.parent_uid.is_none()
            && item.kind.starts_task_intent()
            && item.task_intent_uid.as_deref() == Some(item.uid.as_str())
            && item
                .task_decisions
                .iter()
                .any(|decision| decision.decision_uid == authorization.operator_decision_uid)
    });
    let root = roots
        .next()
        .ok_or_else(|| anyhow::anyhow!("QA correction planning root is missing"))?;
    anyhow::ensure!(
        roots.next().is_none(),
        "QA correction planning root is ambiguous"
    );
    let task_spec_sha256 = task
        .task_spec_sha256
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!("QA correction task specification is missing"))?;
    let decisions = crate::core::planning_work::task_decision_bundle(
        &root.task_decisions,
        &task.task_uid,
        &root.uid,
        root.task_intent_cycle_uid.as_deref(),
        &task.feature_uid,
        task_spec_sha256,
        &task.approved_plan_sha256,
    )?
    .ok_or_else(|| anyhow::anyhow!("QA correction task decision bundle is invalid"))?;
    let direction = root
        .task_decisions
        .iter()
        .find(|decision| decision.decision_uid == authorization.operator_decision_uid)
        .ok_or_else(|| anyhow::anyhow!("QA correction decision is missing"))?;
    anyhow::ensure!(
        decisions.latest_decision_uid == authorization.operator_decision_uid
            && validated_direction == direction
            && current_direction_matches(
                authorization,
                &task.task_uid,
                &task.approved_plan_sha256,
                latest_uid,
                direction,
            ),
        "QA correction decision is stale, revoked, or does not match its authorization"
    );
    Ok(authorization)
}

fn validate_task_checkout(state: &Implementation, runner: &Runner) -> anyhow::Result<()> {
    crate::core::implementation::task_repository::validate_clone_path(state)?;
    crate::core::implementation::repository_cache::RepositoryCache::verify_task_repository(
        &state.task_repository,
        runner,
    )?;
    anyhow::ensure!(
        runner.git(&state.task_repository, &["symbolic-ref", "--short", "HEAD"])? == state.branch,
        "QA correction checkout changed branch"
    );
    Ok(())
}

#[cfg(test)]
#[path = "qa_correction_dispatch_tests.rs"]
mod tests;
