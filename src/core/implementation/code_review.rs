use super::{Implementation, Runner};
use crate::harness::{AiHarness, ExecutionMode, PlanningRequest, ReviewExecutionIdentity};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::Path,
    sync::{Arc, atomic::AtomicBool, mpsc},
};

const MAX_EVIDENCE_ITEM: usize = 12 * 1024;
const RECEIPT_FILE: &str = "code-review-v1.json";

mod recovery;
mod subject;
mod verdict;
pub(in crate::core::implementation) use recovery::{
    ReviewUnableRetryProof, has_fresh_explicit_direction,
    resume_review_unable_without_verification, task_spec_matches_state,
};
use subject::ReviewSubject;

pub(super) fn review_verified(
    planning_store: Option<&crate::artifacts::planning_store::PlanningStore>,
    dir: &Path,
    state: &Implementation,
    lifecycle_task: Option<&crate::core::lifecycle::TaskRecord>,
    harness: &dyn AiHarness,
    runner: &Runner,
    author_identity: Option<&ReviewExecutionIdentity>,
) -> anyhow::Result<()> {
    review_verified_inner(review::ReviewInvocation {
        planning_store,
        dir,
        state,
        lifecycle_task,
        harness,
        runner,
        arbitration: None,
        arbitration_author: author_identity,
    })
}

pub(super) fn verified_author_identity(
    dir: &Path,
    state: &Implementation,
    harness: &dyn AiHarness,
    retry_proof: Option<&ReviewUnableRetryProof>,
) -> anyhow::Result<ReviewExecutionIdentity> {
    let head = state.verified_head.as_deref().ok_or_else(|| {
        anyhow::anyhow!("Independent code review is blocked: verified task head is missing")
    })?;
    if let Some(proof) = retry_proof {
        let author = ReviewExecutionIdentity {
            execution_id: proof.author_run_id.clone(),
            session_id: proof.author_session_id.clone(),
            runtime_qa_screenshot_review: None,
        };
        review::validate_author_report_binding(dir, head, &author)?;
        return Ok(author);
    }
    review::resolve_review_author(dir, head, harness, None)
}

pub(in crate::core::implementation) fn verified_qa_correction_author_identity(
    dir: &Path,
    state: &Implementation,
) -> anyhow::Result<ReviewExecutionIdentity> {
    let head = state.verified_head.as_deref().ok_or_else(|| {
        anyhow::anyhow!("Independent code review is blocked: verified task head is missing")
    })?;
    review::load_saved_verified_author_identity(dir, head)
}

pub(in crate::core::implementation) fn persist_qa_correction_author_identity(
    dir: &Path,
    head: &str,
    report: &[u8],
    author: &ReviewExecutionIdentity,
) -> anyhow::Result<()> {
    review::persist_verified_author_identity(dir, head, report, author)
}

pub(in crate::core::implementation) fn persist_qa_correction_handoff(
    dir: &Path,
    task: &crate::core::lifecycle::TaskRecord,
    planning_item_uid: &str,
    report: &[u8],
    author: &ReviewExecutionIdentity,
) -> anyhow::Result<()> {
    review::persist_qa_correction_handoff(dir, task, planning_item_uid, report, author)
}

pub(in crate::core::implementation) fn restore_qa_correction_author_identity(
    dir: &Path,
    task: &crate::core::lifecycle::TaskRecord,
    planning_item_uid: &str,
    head: &str,
    report: &[u8],
) -> anyhow::Result<()> {
    review::restore_qa_correction_author_identity(dir, task, planning_item_uid, head, report)
}

pub(in crate::core::implementation) fn clear_qa_correction_handoff(
    dir: &Path,
) -> anyhow::Result<()> {
    review::clear_qa_correction_handoff(dir)
}

#[derive(Clone, Debug)]
pub(crate) struct CodeReviewArbitrationContext {
    pub(crate) task_uid: String,
    pub(crate) finding_id: String,
    pub(crate) subject_hash: String,
    pub(crate) head_sha: String,
    pub(crate) diff_hash: String,
    pub(crate) prior_reviewer_run_id: String,
    pub(crate) finding_fingerprint: String,
    pub(crate) finding_record: String,
    pub(crate) rationale: String,
}

pub(super) fn arbitrate_persisted_finding(
    planning_store: &crate::artifacts::planning_store::PlanningStore,
    state_root: &Path,
    ticket: &str,
    harness: &dyn AiHarness,
    runner: &Runner,
    context: &CodeReviewArbitrationContext,
) -> anyhow::Result<ManagerCodeReviewFindings> {
    let dir = super::state_dir_for_task(state_root, ticket, Some(&context.task_uid))?;
    let state = super::read_state_file(&dir.join("state.json"))?;
    anyhow::ensure!(
        state.task_uid.as_deref() == Some(context.task_uid.as_str()),
        "Code-review arbitration task identity changed"
    );
    let lifecycle = crate::core::lifecycle::LifecycleStore::new(planning_store);
    let task = lifecycle
        .task_for_planning_item(&context.task_uid)?
        .ok_or_else(|| anyhow::anyhow!("Contested code-review task no longer exists"))?;
    anyhow::ensure!(
        task.phase == crate::core::lifecycle::TaskPhase::Repairing
            && task.reviewed_code_subject_sha256.as_deref() == Some(&context.subject_hash)
            && task.reviewed_code_head_sha.as_deref() == state.verified_head.as_deref(),
        "Contested code-review subject is no longer the current repair subject"
    );
    let prior = load_receipt(&dir, &context.task_uid)?
        .ok_or_else(|| anyhow::anyhow!("Contested code finding has no validated prior review"))?;
    let prior_reviewer_run_id = prior.reviewer_run_id.clone();
    anyhow::ensure!(
        prior.subject_hash == context.subject_hash
            && prior.head_sha == context.head_sha
            && prior.diff_hash == context.diff_hash
            && prior.reviewer_run_id == context.prior_reviewer_run_id,
        "Code-review arbitration request does not match the current validated review"
    );
    let author = ReviewExecutionIdentity {
        execution_id: prior.author_run_id.clone(),
        session_id: prior.author_session_id.clone(),
        runtime_qa_screenshot_review: None,
    };
    if let Err(error) = review_verified_for_arbitration(
        planning_store,
        &dir,
        &state,
        Some(&task),
        harness,
        runner,
        context,
    ) && is_provider_capability_expiry(&error)
    {
        return Err(error);
    }
    let reviewed = load_receipt(&dir, &context.task_uid)?
        .ok_or_else(|| anyhow::anyhow!("Code-review arbitration did not persist a receipt"))?;
    anyhow::ensure!(
        reviewed.reviewer_run_id != prior_reviewer_run_id
            && reviewed.subject_hash != prior.subject_hash
            && reviewed.head_sha == prior.head_sha
            && reviewed.diff_hash == prior.diff_hash,
        "Code-review arbitration did not create a new independent current-subject receipt"
    );
    persist_lifecycle_review(planning_store, &dir, &state, runner, Some(&author), None)?;
    manager_findings_for_task(state_root, ticket, &context.task_uid)?
        .ok_or_else(|| anyhow::anyhow!("Code-review arbitration receipt could not be loaded"))
}

pub(super) fn review_verified_for_arbitration(
    planning_store: &crate::artifacts::planning_store::PlanningStore,
    dir: &Path,
    state: &Implementation,
    lifecycle_task: Option<&crate::core::lifecycle::TaskRecord>,
    harness: &dyn AiHarness,
    runner: &Runner,
    context: &CodeReviewArbitrationContext,
) -> anyhow::Result<()> {
    let prior =
        load_receipt(dir, state.task_uid.as_deref().unwrap_or_default())?.ok_or_else(|| {
            anyhow::anyhow!("Contested code finding has no validated prior review receipt")
        })?;
    anyhow::ensure!(
        prior.subject_hash == context.subject_hash
            && prior
                .verdict
                .findings
                .iter()
                .any(|finding| finding.id == context.finding_id
                    && finding_fingerprint(finding) == context.finding_fingerprint),
        "Contested code finding no longer matches the current independent review receipt"
    );
    let author = ReviewExecutionIdentity {
        execution_id: prior.author_run_id,
        session_id: prior.author_session_id,
        runtime_qa_screenshot_review: None,
    };
    review_verified_inner(review::ReviewInvocation {
        planning_store: Some(planning_store),
        dir,
        state,
        lifecycle_task,
        harness,
        runner,
        arbitration: Some(context),
        arbitration_author: Some(&author),
    })
}

mod review;
use review::review_verified_inner;
pub(in crate::core::implementation) use review::validate_review_retry_inputs;

mod lifecycle;
mod request;
use request::{CodeReviewRequestInput, build_request};

pub(super) fn is_provider_capability_expiry(error: &anyhow::Error) -> bool {
    matches!(
        error.downcast_ref::<crate::error::AppError>(),
        Some(crate::error::AppError::ProviderCapabilityEvidenceExpired { .. })
    )
}

pub(super) fn persist_lifecycle_review(
    planning_store: &crate::artifacts::planning_store::PlanningStore,
    dir: &Path,
    state: &Implementation,
    runner: &Runner,
    expected_author: Option<&ReviewExecutionIdentity>,
    retry_proof: Option<&ReviewUnableRetryProof>,
) -> anyhow::Result<bool> {
    let Some(task_uid) = state.task_uid.as_deref() else {
        return Ok(false);
    };
    let Some(receipt) = load_receipt(dir, task_uid)? else {
        return Ok(false);
    };
    // Older tasks can have a stable Markdown identity and independent review
    // receipt without a lifecycle record. Publication uses the same explicit
    // legacy fallback when no lifecycle task exists; keep review persistence
    // consistent with that contract. Existing records remain strictly gated.
    let lifecycle_store = crate::core::lifecycle::LifecycleStore::new(planning_store);
    let Some(task) = lifecycle_store.task_for_planning_item(task_uid)? else {
        return Ok(false);
    };
    // Retrying an already recorded failed review can re-encounter its receipt
    // before a fresh author identity is installed. Skip only this exact prior
    // failure; stale successful receipts and unrecorded failures still fail
    // the author identity check in lifecycle persistence.
    if skip_recorded_failed_review_retry(&task, &receipt) {
        return Ok(false);
    }
    lifecycle::record_lifecycle_review(
        planning_store,
        dir,
        state,
        runner,
        expected_author,
        &receipt,
        retry_proof,
    )?;
    recovery::clear_retry_prior_receipt(dir)?;
    Ok(true)
}

fn skip_recorded_failed_review_retry(
    task: &crate::core::lifecycle::TaskRecord,
    receipt: &CodeReviewReceiptV1,
) -> bool {
    !receipt.verdict.pass
        && task.planning_item_uid.as_deref() == Some(receipt.task_uid.as_str())
        && task.reviewed_code_subject_sha256.as_deref() == Some(receipt.subject_hash.as_str())
        && task.reviewed_code_head_sha.as_deref() == Some(receipt.head_sha.as_str())
        && task.code_review.as_ref().is_some_and(|gate| {
            gate.decision == crate::core::lifecycle::GateDecision::ChangesRequested
                && gate.actor == crate::core::lifecycle::GateActor::IndependentReviewer
                && gate.subject_uid == task.task_uid
                && gate.subject_sha256 == receipt.diff_hash
                && gate.author_run_id.as_deref() == Some(receipt.author_run_id.as_str())
                && gate.author_session_id.as_deref() == Some(receipt.author_session_id.as_str())
                && gate.reviewer_run_id.as_deref() == Some(receipt.reviewer_run_id.as_str())
                && gate.reviewer_session_id.as_deref() == Some(receipt.reviewer_session_id.as_str())
        })
}
#[cfg(test)]
#[path = "code_review/tests.rs"]
mod tests;

mod support;
use support::{digest, ensure_identity, git_head, is_uuid, requirement_matrix};

mod receipt;
use receipt::{
    CodeReviewReceiptV1, is_approved_verdict, load_receipt,
    same_code_failed_review_requires_manager_resolution, uses_current_prompt, validate_receipt,
};
mod manager_findings;
pub(crate) use manager_findings::{
    ManagerCodeReviewFindings, finding_fingerprint, manager_findings_for_task, receipt_binding,
};

#[cfg(target_os = "linux")]
mod workflow;
#[cfg(target_os = "linux")]
pub(crate) use workflow::{AggregateContext, AggregateReview, review_aggregate};
