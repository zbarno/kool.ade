use std::path::Path;

pub(super) fn exactly_once(values: &[String], expected: &str) -> bool {
    values
        .iter()
        .filter(|value| value.as_str() == expected)
        .count()
        == 1
}

pub(super) fn exact_gate_refs(
    gate: &crate::core::lifecycle::GateReceipt,
    receipt: &super::super::CodeReviewReceiptV1,
    review_sha256: &str,
) -> bool {
    let mut expected = receipt.evidence_ids.clone();
    expected.extend([
        "review-checklist-evidence:v1".to_owned(),
        format!("review-receipt-sha256:{review_sha256}"),
    ]);
    if gate
        .evidence_refs
        .last()
        .is_some_and(|reference| reference.starts_with("verification-sha256:"))
    {
        if receipt.review_evidence_sha256.len() != 64
            || !receipt
                .review_evidence_sha256
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            || !exactly_once(&receipt.evidence_ids, "application-verification-results-v1")
        {
            return false;
        }
        expected.push(format!(
            "verification-sha256:{}",
            receipt.review_evidence_sha256
        ));
    }
    gate.evidence_refs == expected
}

pub(super) fn feature_uid(ticket: &str) -> Option<String> {
    ticket
        .lines()
        .find_map(|line| line.strip_prefix("Feature: "))
        .and_then(|value| {
            crate::core::workflow::feature_ids_in(value)
                .into_iter()
                .next()
        })
}

pub(super) fn canonical_direction(
    store: &crate::artifacts::planning_store::PlanningStore,
    task: &crate::core::lifecycle::TaskRecord,
    prior_authorization: &crate::core::lifecycle::ConsolidatedRepairAuthorizationV1,
    prior_plan: &crate::core::lifecycle::CorrectivePlanV1,
    active_authorization: &crate::core::lifecycle::ConsolidatedRepairAuthorizationV1,
    active_plan: &crate::core::lifecycle::CorrectivePlanV1,
) -> anyhow::Result<crate::core::planning_work::TaskDecisionRecordV1> {
    use crate::core::{lifecycle::GateActor, planning_work};
    let work = planning_work::load(store)?;
    let roots = work
        .iter()
        .filter(|item| {
            item.parent_uid.is_none()
                && item.kind.starts_task_intent()
                && item.task_intent_root_uid() == Some(item.uid.as_str())
                && item.feature_uid.as_deref() == Some(task.feature_uid.as_str())
        })
        .collect::<Vec<_>>();
    anyhow::ensure!(roots.len() == 1, "invalid direction owner");
    let root = roots[0];
    let prior_matches = root
        .task_decisions
        .iter()
        .filter(|decision| decision.decision_uid == prior_authorization.direction_decision_uid)
        .collect::<Vec<_>>();
    let active_matches = root
        .task_decisions
        .iter()
        .filter(|decision| decision.decision_uid == active_authorization.direction_decision_uid)
        .collect::<Vec<_>>();
    anyhow::ensure!(
        prior_matches.len() == 1 && active_matches.len() == 1,
        "invalid direction"
    );
    let prior_direction = prior_matches[0];
    let active_direction = active_matches[0];
    let immutable_owner =
        crate::core::lifecycle::plan_snapshot::workflow_task_intent(store, &task.feature_uid)
            .map_err(|error| {
                anyhow::anyhow!("cannot validate immutable TaskIntent owner: {error}")
            })?;
    anyhow::ensure!(
        immutable_owner.is_none_or(|owner| owner.to_string() == root.uid),
        "invalid direction owner"
    );
    let task_spec_sha256 = task.task_spec_sha256.as_deref().unwrap_or_default();
    let bundle = planning_work::task_decision_bundle(
        &root.task_decisions,
        &task.task_uid,
        &root.uid,
        root.task_intent_cycle_uid.as_deref(),
        &task.feature_uid,
        task_spec_sha256,
        &task.approved_plan_sha256,
    )?
    .ok_or_else(|| anyhow::anyhow!("invalid direction bundle"))?;
    let authorized_review = task
        .review_history
        .iter()
        .find(|review| review.receipt_uid == prior_authorization.review_receipt_uid)
        .ok_or_else(|| anyhow::anyhow!("missing prior authorizing review"))?;
    let latest_rejection = task
        .review_history
        .last()
        .ok_or_else(|| anyhow::anyhow!("missing terminal rejection"))?;
    anyhow::ensure!(
        bundle.latest_decision_uid == active_authorization.direction_decision_uid
            && bundle.latest_direction == *active_direction
            && direction_matches(prior_direction, task, root, prior_authorization, prior_plan,)
            && direction_matches(
                active_direction,
                task,
                root,
                active_authorization,
                active_plan,
            )
            && authorized_review.validate().is_ok()
            && authorized_review.actor == GateActor::IndependentReviewer
            && authorized_review.decision == crate::core::lifecycle::GateDecision::ChangesRequested
            && authorized_review.subject_sha256 == prior_authorization.review_diff_sha256
            && prior_direction.created_at_unix_ms > authorized_review.recorded_at_unix_ms
            && latest_rejection.validate().is_ok()
            && latest_rejection.actor == GateActor::IndependentReviewer
            && latest_rejection.decision == crate::core::lifecycle::GateDecision::ChangesRequested
            && prior_direction.created_at_unix_ms < latest_rejection.recorded_at_unix_ms,
        "invalid direction binding"
    );
    Ok(prior_direction.clone())
}

fn direction_matches(
    direction: &crate::core::planning_work::TaskDecisionRecordV1,
    task: &crate::core::lifecycle::TaskRecord,
    root: &crate::core::planning_work::Work,
    authorization: &crate::core::lifecycle::ConsolidatedRepairAuthorizationV1,
    plan: &crate::core::lifecycle::CorrectivePlanV1,
) -> bool {
    use crate::core::{lifecycle::GateActor, planning_work};
    let task_spec_sha256 = task.task_spec_sha256.as_deref().unwrap_or_default();
    direction.validate().is_ok()
        && direction.authority == GateActor::User
        && direction.source == planning_work::TaskDecisionSourceV1::ExplicitImplementationDirection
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
        && direction.authorization_receipt.subject_sha256 == plan.direction_sha256
        && plan.decision_uid == direction.decision_uid
        && plan.items.first().is_some_and(|item| {
            item.instruction
                .split_ascii_whitespace()
                .any(|token| token == "require-new-rust-tests")
        })
        && crate::core::lifecycle::CorrectivePlanItemV1::parse_direction(
            &direction.decision_uid,
            &direction.text,
        )
        .is_ok_and(|items| items == plan.items)
}

pub(super) fn git_output(
    repo: &Path,
    args: &[&str],
    runner: &super::super::super::Runner,
) -> anyhow::Result<String> {
    runner
        .git_output_bounded(repo, args, 1024 * 1024)
        .map(|value| value.trim().to_owned())
}

pub(super) fn verify_saved_repository(
    state_root: &Path,
    state: &crate::core::implementation::Implementation,
    runner: &super::super::super::Runner,
) -> anyhow::Result<()> {
    super::super::super::task_repository::validate_task_path(state_root, state)?;
    let path = &state.task_repository;
    let metadata = std::fs::symlink_metadata(path)?;
    anyhow::ensure!(
        metadata.is_dir() && !metadata.file_type().is_symlink(),
        "invalid task repository"
    );
    anyhow::ensure!(
        path.canonicalize()?
            == path
                .parent()
                .ok_or_else(|| anyhow::anyhow!("invalid task repository"))?
                .canonicalize()?
                .join(
                    path.file_name()
                        .ok_or_else(|| anyhow::anyhow!("invalid task repository"))?
                ),
        "invalid task repository"
    );
    super::super::super::repository_cache::RepositoryCache::verify_task_repository(path, runner)
}

pub(super) fn git_bytes(
    repo: &Path,
    args: &[&str],
    runner: &super::super::super::Runner,
) -> anyhow::Result<Vec<u8>> {
    let output_dir = tempfile::tempdir()?;
    let output = output_dir.path().join("git-output");
    runner.git_to_file_bounded(repo, args, &output, 512 * 1024)?;
    Ok(std::fs::read(output)?)
}
