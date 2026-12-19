use super::{Runner, digest, load_receipt};
use crate::artifacts::planning_store::PlanningStore;
use crate::core::lifecycle::{GateActor, GateDecision, TaskPhase, TaskRecord};
use std::time::{Duration, Instant};
mod adoption;
pub(super) mod alias_proof;
mod diagnostics;
mod helpers;
mod subject;
mod validation;
use adoption::{prior_evidence_plan, verify_active_evidence};
use diagnostics::{ensure_state, invalid_state};
use helpers::{
    canonical_direction, exact_gate_refs, exactly_once, feature_uid, git_bytes, git_output,
    verify_saved_repository,
};
use validation::{expected_items, pairs, validate_failed_verdict, validate_test_marker};

#[cfg(test)]
#[path = "failed_checklist/tests.rs"]
mod tests;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct FailedChecklistEvidence {
    pub(crate) review_sha256: String,
    pub(crate) pairs: Vec<(String, String)>,
    pub(crate) failed_item_indexes: Vec<u8>,
    pub(crate) alias_proofs: Vec<alias_proof::FailedChecklistAliasProof>,
}

pub(crate) fn failed_checklist_evidence(
    planning_store: &PlanningStore,
    ticket: &str,
    task: &TaskRecord,
) -> anyhow::Result<FailedChecklistEvidence> {
    let runner = Runner {
        gh: String::new(),
        runtime_config_source: None,
        deadline: Instant::now() + Duration::from_secs(30),
        cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        progress: std::sync::mpsc::channel().0,
        authorization_verifier: None,
    };
    failed_checklist_evidence_inner(planning_store, ticket, task, &runner)
        .map_err(|_| anyhow::anyhow!("Failed checklist evidence is unavailable"))
}

fn failed_checklist_evidence_inner(
    planning_store: &PlanningStore,
    ticket: &str,
    task: &TaskRecord,
    runner: &Runner,
) -> anyhow::Result<FailedChecklistEvidence> {
    task.validate().map_err(anyhow::Error::msg)?;
    ensure_state(
        task.phase == TaskPhase::Repairing && task.pr_work_item_uid.is_none(),
        "task-phase-and-pr-state",
    )?;
    let active_plan = task
        .corrective_plan
        .as_ref()
        .ok_or_else(|| invalid_state("active-corrective-plan"))?;
    let current_authorization = task
        .consolidated_repair
        .as_ref()
        .ok_or_else(|| invalid_state("active-repair-authorization"))?;
    let (plan, authorization) = prior_evidence_plan(task, active_plan, current_authorization)?;
    ensure_state(
        plan.task_spec_sha256 == task.task_spec_sha256.clone().unwrap_or_default()
            && plan.approved_plan_sha256 == task.approved_plan_sha256,
        "plan-task-spec-and-approval-binding",
    )?;
    ensure_state(
        authorization.consumed
            && authorization.corrective_plan.is_some()
            && task
                .planning_item_uid
                .as_deref()
                .is_some_and(|uid| uid != task.task_uid),
        "consumed-authorization-and-distinct-planning-identity",
    )?;
    let planning_uid = task
        .planning_item_uid
        .as_deref()
        .ok_or_else(|| invalid_state("planning-item-identity"))?;
    let (current_ticket_text, current_uid, current_metadata) =
        super::super::task::read_ticket_and_identity(planning_store, ticket)?;
    anyhow::ensure!(
        current_uid.as_deref() == Some(planning_uid),
        "invalid ticket identity"
    );
    let state_root = &planning_store.root;
    // The current ticket path is a hint. The unique saved record is owned by
    // the verified planning UID, so a moved document can reuse its evidence.
    let dir = super::super::state_paths::state_dir_by_task_uid(state_root, planning_uid)?
        .ok_or_else(|| invalid_state("saved-state-directory"))?;
    let state_path = dir.join("state.json");
    let state_meta = std::fs::symlink_metadata(&state_path)?;
    ensure_state(
        state_meta.is_file() && !state_meta.file_type().is_symlink(),
        "saved-state-regular-file",
    )?;
    let state = super::super::read_state_file(&state_path)?;
    ensure_state(
        state.task_uid.as_deref() == Some(planning_uid)
            && state.ticket_text == current_ticket_text
            && current_metadata.as_ref().is_some_and(|metadata| {
                Some(metadata.repository_id.as_str()) == state.repository_id.as_deref()
            })
            && super::recovery::task_spec_matches_state(task, &state)?
            && state.verified_head.as_deref() == task.reviewed_code_head_sha.as_deref()
            && state.pr_url.is_none()
            && state.merged_commit.is_none()
            && state.pr_state.is_none()
            && !task.has_active_qa_correction(),
        "saved-state-ticket-and-review-binding",
    )?;
    verify_saved_repository(state_root, &state, runner)?;
    ensure_state(
        super::super::task_repository::branch_for_path(&state, &state.task_repository)?
            == state.branch,
        "assigned-clone-path-and-branch",
    )?;
    let head = state
        .verified_head
        .as_deref()
        .ok_or_else(|| invalid_state("verified-head-present"))?;
    ensure_state(
        git_output(&state.task_repository, &["rev-parse", "HEAD"], runner)? == head
            && git_output(
                &state.task_repository,
                &["branch", "--show-current"],
                runner,
            )? == state.branch,
        "verified-head-and-branch-match-git",
    )?;
    let diff = git_bytes(
        &state.task_repository,
        &[
            "diff",
            "--binary",
            &format!("{}...{}", state.base_commit, head),
        ],
        runner,
    )?;
    ensure_state(
        git_output(
            &state.task_repository,
            &["status", "--porcelain", "--untracked-files=all"],
            runner,
        )?
        .is_empty(),
        "assigned-clone-is-clean",
    )?;
    ensure_state(
        head != plan.rejected_head_sha,
        "head-differs-from-rejected-head",
    )?;

    let receipt =
        load_receipt(&dir, planning_uid)?.ok_or_else(|| invalid_state("saved-review-receipt"))?;
    let summary = super::manager_findings_for_task(state_root, ticket, planning_uid)?
        .ok_or_else(|| invalid_state("manager-review-summary"))?;
    let gate = task
        .review_history
        .last()
        .ok_or_else(|| invalid_state("latest-review-gate"))?;
    let prompt_sha256 = receipt.prompt.identity_sha256();
    let feature_uid =
        feature_uid(&state.ticket_text).ok_or_else(|| invalid_state("feature-identity"))?;
    let gate_uid = uuid::Uuid::new_v5(
        &uuid::Uuid::parse_str(&task.task_uid)
            .map_err(|_| invalid_state("lifecycle-task-identity"))?,
        format!(
            "code-review-receipt:v1:{}:{}",
            receipt.subject_hash, receipt.reviewer_run_id
        )
        .as_bytes(),
    )
    .hyphenated()
    .to_string();
    ensure_state(
        task.code_review.as_ref() == Some(gate)
            && gate.validate().is_ok()
            && gate.actor == GateActor::IndependentReviewer
            && gate.decision == GateDecision::ChangesRequested
            && gate.receipt_uid == gate_uid
            && gate.subject_uid == task.task_uid
            && gate.subject_sha256 == receipt.diff_hash
            && gate.prompt_manifest.as_ref() == Some(&receipt.prompt)
            && gate.prompt_sha256.as_deref() == Some(prompt_sha256.as_str())
            && gate.reviewer_run_id.as_deref() == Some(receipt.reviewer_run_id.as_str())
            && gate.reviewer_session_id.as_deref() == Some(receipt.reviewer_session_id.as_str())
            && gate.author_run_id.as_deref() == Some(receipt.author_run_id.as_str())
            && gate.author_session_id.as_deref() == Some(receipt.author_session_id.as_str())
            && receipt.task_uid == planning_uid
            && receipt.feature_uid == feature_uid
            && receipt.base_sha == state.base_commit
            && receipt.head_sha == head
            && receipt.head_sha != plan.rejected_head_sha
            && receipt.subject_hash
                == task
                    .reviewed_code_subject_sha256
                    .clone()
                    .unwrap_or_default()
            && receipt.diff_hash == task.implementation_sha256.clone().unwrap_or_default()
            && receipt.diff_hash == digest(&diff)
            && summary.task_uid == receipt.task_uid
            && summary.subject_hash == receipt.subject_hash
            && summary.diff_hash == receipt.diff_hash
            && summary.head_sha == receipt.head_sha
            && summary.prompt_hash == prompt_sha256
            && summary.reviewer_run_id == receipt.reviewer_run_id
            && summary.reviewer_session_id == receipt.reviewer_session_id
            && summary.author_run_id == receipt.author_run_id
            && summary.author_session_id == receipt.author_session_id
            && summary.pass == receipt.verdict.pass
            && summary.outcome == receipt.verdict.outcome
            && summary.coverage == receipt.verdict.coverage
            && summary.untested == receipt.verdict.untested
            && summary.findings == receipt.verdict.findings
            && receipt.diff_hash != plan.rejected_diff_sha256
            && receipt.subject_hash != plan.rejected_subject_sha256
            && plan.approved_plan_sha256 == task.approved_plan_sha256
            && plan.rejected_receipt_uid != gate.receipt_uid,
        "receipt-gate-identity-review-author-and-disk-bindings",
    )?;
    let review_sha256 = digest(&serde_json::to_vec(&receipt)?);
    let digest_refs = gate
        .evidence_refs
        .iter()
        .filter(|reference| reference.starts_with("review-receipt-sha256:"))
        .collect::<Vec<_>>();
    ensure_state(
        digest_refs.len() == 1
            && digest_refs[0] == &format!("review-receipt-sha256:{review_sha256}")
            && exactly_once(&receipt.evidence_ids, "validated-repair-checklist-v1")
            && exactly_once(&receipt.evidence_ids, "checklist-test-bindings-v1")
            && exact_gate_refs(gate, &receipt, &review_sha256),
        "receipt-evidence-reference-manifest",
    )?;
    let expected = expected_items(plan)?;
    validate_failed_verdict(&receipt, &expected)?;
    let failed_item_indexes = validation::failed_item_indexes(&receipt, &expected)?;

    let author = crate::harness::ReviewExecutionIdentity {
        execution_id: receipt.author_run_id.clone(),
        session_id: receipt.author_session_id.clone(),
        runtime_qa_screenshot_review: None,
    };
    let report_text = super::review::load_bound_verified_report(&dir, head, Some(&author))?;
    let app = super::review::evidence::from_bound_report(planning_uid, head, &report_text)?
        .ok_or_else(|| invalid_state("bound-author-report"))?;
    ensure_state(
        receipt.review_evidence_sha256.len() == 64
            && exactly_once(&receipt.evidence_ids, "application-verification-results-v1")
            && receipt.review_evidence_sha256
                == super::review::evidence::retry_evidence_hash(Some(&app))?,
        "application-verification-evidence-binding",
    )?;
    let direction = canonical_direction(
        planning_store,
        task,
        authorization,
        plan,
        current_authorization,
        active_plan,
    )?;
    validate_test_marker(&direction.text)?;
    validation::validate_report_bindings(&report_text, &expected, &receipt)?;
    let alias_proofs = subject::aliases_for_plan(
        subject::RejectedSubjectInput {
            store: planning_store,
            state: &state,
            task,
            plan,
            authorization,
            current_authorization,
            active_plan,
            receipt: &receipt,
            report: &report_text,
            runner,
        },
        &expected,
    )?;
    let evidence = FailedChecklistEvidence {
        review_sha256,
        pairs: pairs(&receipt, &expected)?,
        failed_item_indexes,
        alias_proofs,
    };
    if !current_authorization.consumed {
        verify_active_evidence(active_plan, &evidence)?;
    }
    Ok(evidence)
}
