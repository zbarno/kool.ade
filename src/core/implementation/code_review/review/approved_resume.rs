use super::*;

pub(super) fn persisted_approved_gate_uid(
    task: &crate::core::lifecycle::TaskRecord,
    receipt: &CodeReviewReceiptV1,
    feature_id: &str,
) -> Option<String> {
    if !is_approved_verdict(&receipt.verdict) {
        return None;
    }
    let gate = task.code_review.as_ref()?;
    if task.phase != crate::core::lifecycle::TaskPhase::AwaitingRuntimeQa
        || task.planning_item_uid.as_deref() != Some(receipt.task_uid.as_str())
        || task.planning_item_uid.as_deref() == Some(task.task_uid.as_str())
        || uuid::Uuid::parse_str(&task.task_uid).is_err()
        || uuid::Uuid::parse_str(&task.feature_uid).is_err()
        || receipt.feature_uid != feature_id
        || task.implementation_sha256.as_deref() != Some(receipt.diff_hash.as_str())
        || task.reviewed_code_head_sha.as_deref() != Some(receipt.head_sha.as_str())
        || task.reviewed_code_subject_sha256.as_deref() != Some(receipt.subject_hash.as_str())
        || gate.decision != crate::core::lifecycle::GateDecision::Approved
        || gate.actor != crate::core::lifecycle::GateActor::IndependentReviewer
        || gate.subject_uid != task.task_uid
        || gate.subject_sha256 != receipt.diff_hash
        || gate.prompt_sha256.as_deref() != Some(receipt.prompt.identity_sha256().as_str())
        || gate.prompt_manifest.as_ref() != Some(&receipt.prompt)
        || gate.reviewer_run_id.as_deref() != Some(receipt.reviewer_run_id.as_str())
        || gate.reviewer_session_id.as_deref() != Some(receipt.reviewer_session_id.as_str())
        || gate.author_run_id.as_deref() != Some(receipt.author_run_id.as_str())
        || gate.author_session_id.as_deref() != Some(receipt.author_session_id.as_str())
        || !super::super::checklist_evidence::aggregate_receipt_matches(gate, receipt)
    {
        return None;
    }
    let mut expected_evidence_refs = receipt.evidence_ids.clone();
    if receipt
        .requirements
        .iter()
        .any(|requirement| requirement.starts_with("direction_item="))
        && receipt
            .evidence_ids
            .iter()
            .any(|id| id == "validated-repair-checklist-v1")
    {
        expected_evidence_refs.push("review-checklist-evidence:v1".into());
        expected_evidence_refs.push(format!(
            "review-receipt-sha256:{}",
            digest(&serde_json::to_vec(receipt).ok()?)
        ));
    }
    let exact_evidence_refs = gate.evidence_refs == expected_evidence_refs
        || (receipt.review_evidence_sha256.len() == 64
            && receipt
                .evidence_ids
                .iter()
                .any(|id| id == "application-verification-results-v1")
            && {
                expected_evidence_refs.push(format!(
                    "verification-sha256:{}",
                    receipt.review_evidence_sha256
                ));
                gate.evidence_refs == expected_evidence_refs
            });
    if !exact_evidence_refs {
        return None;
    }
    let uid = uuid::Uuid::new_v5(
        &uuid::Uuid::parse_str(&task.task_uid).ok()?,
        format!(
            "code-review-receipt:v1:{}:{}",
            receipt.subject_hash, receipt.reviewer_run_id
        )
        .as_bytes(),
    )
    .hyphenated()
    .to_string();
    (gate.receipt_uid == uid && task.review_history.last() == Some(gate)).then_some(uid)
}

#[allow(clippy::too_many_arguments)] // These values preserve the separate approval and retry authorization bindings.
pub(super) fn resume_approved_author_if_current(
    dir: &std::path::Path,
    head: &str,
    task_uid: &str,
    feature_id: &str,
    diff_hash: &str,
    lifecycle_task: Option<&crate::core::lifecycle::TaskRecord>,
    prior_receipt: Option<&CodeReviewReceiptV1>,
    retry_proof: Option<&super::super::ReviewUnableRetryProof>,
) -> anyhow::Result<Option<ReviewExecutionIdentity>> {
    let approval_is_current = lifecycle_task.is_some_and(|task| {
        task.phase == crate::core::lifecycle::TaskPhase::AwaitingRuntimeQa
            && task.reviewed_code_head_sha.as_deref() == Some(head)
    });
    let Some(receipt) =
        prior_receipt.filter(|receipt| receipt.task_uid == task_uid && receipt.head_sha == head)
    else {
        anyhow::ensure!(
            !approval_is_current,
            "Persisted lifecycle approval has no exact current CodeReviewer receipt; refusing to replace its proof"
        );
        return Ok(None);
    };
    super::super::receipt::validate_receipt(receipt)?;
    if !is_approved_verdict(&receipt.verdict) {
        anyhow::ensure!(
            !approval_is_current,
            "Persisted lifecycle approval no longer matches the current CodeReviewer receipt; refusing to replace its proof"
        );
        return Ok(None);
    }
    anyhow::ensure!(
        receipt.diff_hash == diff_hash,
        "Approved CodeReviewer receipt does not match the current verified diff; refusing a second review"
    );
    if approval_is_current {
        let task = lifecycle_task.expect("current approval requires lifecycle task");
        anyhow::ensure!(
            persisted_approved_gate_uid(task, receipt, feature_id).is_some(),
            "Approved CodeReviewer receipt does not match the exact current lifecycle approval; refusing a second review"
        );
    } else if lifecycle_task.is_some_and(|task| {
        retry_proof.is_some_and(|proof| {
            retry_proof_matches_repairing_approval(task, receipt, proof, feature_id)
        })
    }) {
        // A validated evidence-only retry can crash after writing the approved
        // receipt but before replacing its prior negative lifecycle gate.
    } else {
        anyhow::ensure!(
            lifecycle_task.is_some_and(|task| {
                matches!(
                    task.phase,
                    crate::core::lifecycle::TaskPhase::AwaitingReview
                        | crate::core::lifecycle::TaskPhase::ReReview
                ) && task.planning_item_uid.as_deref() == Some(task_uid)
                    && task.implementation_sha256.as_deref() == Some(diff_hash)
            }),
            "Approved CodeReviewer receipt has no matching pre-persistence review lifecycle state"
        );
    }
    let author = super::author_identity::load_saved_verified_author_identity(dir, head)?;
    anyhow::ensure!(
        author.execution_id == receipt.author_run_id
            && author.session_id == receipt.author_session_id,
        "Saved verified author identity does not match the approved CodeReviewer receipt"
    );
    super::author_identity::load_bound_verified_report(dir, head, Some(&author))?;
    Ok(Some(author))
}

pub(super) fn retry_proof_matches_repairing_approval(
    task: &crate::core::lifecycle::TaskRecord,
    receipt: &CodeReviewReceiptV1,
    proof: &super::super::ReviewUnableRetryProof,
    feature_id: &str,
) -> bool {
    let Some(gate) = task.code_review.as_ref() else {
        return false;
    };
    task.phase == crate::core::lifecycle::TaskPhase::Repairing
        && task.review_history.last() == Some(gate)
        && task.planning_item_uid.as_deref() == Some(receipt.task_uid.as_str())
        && task.planning_item_uid.as_deref() != Some(task.task_uid.as_str())
        && receipt.feature_uid == feature_id
        && task.implementation_sha256.as_deref() == Some(proof.diff_sha256.as_str())
        && task.reviewed_code_head_sha.as_deref() == Some(proof.head_sha.as_str())
        && task.reviewed_code_subject_sha256.as_deref() == Some(proof.prior_subject_sha256.as_str())
        && gate.receipt_uid == proof.prior_lifecycle_receipt_uid
        && gate.actor == crate::core::lifecycle::GateActor::IndependentReviewer
        && gate.decision == crate::core::lifecycle::GateDecision::ChangesRequested
        && gate.subject_uid == task.task_uid
        && gate.subject_sha256 == proof.diff_sha256
        && gate.author_run_id.as_deref() == Some(proof.author_run_id.as_str())
        && gate.author_session_id.as_deref() == Some(proof.author_session_id.as_str())
        && gate.reviewer_run_id.as_deref() == Some(proof.reviewer_run_id.as_str())
        && gate.reviewer_session_id.as_deref() == Some(proof.reviewer_session_id.as_str())
        && is_approved_verdict(&receipt.verdict)
        && receipt.head_sha == proof.head_sha
        && receipt.diff_hash == proof.diff_sha256
        && receipt.subject_hash != proof.prior_subject_sha256
        && receipt.author_run_id == proof.author_run_id
        && receipt.author_session_id == proof.author_session_id
        && receipt.reviewer_run_id != proof.reviewer_run_id
        && receipt.reviewer_session_id != proof.reviewer_session_id
        && receipt.review_evidence_sha256 == proof.verification_sha256
        && receipt
            .evidence_ids
            .iter()
            .any(|id| id == "application-verification-results-v1")
        && proof.prior_receipt_sha256.len() == 64
}

pub(super) struct ReviewAuthorRequest<'a> {
    pub(super) dir: &'a std::path::Path,
    pub(super) head: &'a str,
    pub(super) task_uid: &'a str,
    pub(super) feature_id: &'a str,
    pub(super) diff_hash: &'a str,
    pub(super) lifecycle_task: Option<&'a crate::core::lifecycle::TaskRecord>,
    pub(super) prior_receipt: Option<&'a CodeReviewReceiptV1>,
    pub(super) retry_proof: Option<&'a super::super::ReviewUnableRetryProof>,
    pub(super) harness: &'a dyn AiHarness,
    pub(super) author_override: Option<&'a ReviewExecutionIdentity>,
}

pub(super) fn author_for_review_request(
    request: ReviewAuthorRequest<'_>,
) -> anyhow::Result<ReviewExecutionIdentity> {
    let ReviewAuthorRequest {
        dir,
        head,
        task_uid,
        feature_id,
        diff_hash,
        lifecycle_task,
        prior_receipt,
        retry_proof,
        harness,
        author_override,
    } = request;
    let author = match resume_approved_author_if_current(
        dir,
        head,
        task_uid,
        feature_id,
        diff_hash,
        lifecycle_task,
        prior_receipt,
        retry_proof,
    )? {
        Some(author) => {
            if let Some(expected) = author_override {
                anyhow::ensure!(
                    author.execution_id == expected.execution_id
                        && author.session_id == expected.session_id,
                    "Independent code review is blocked: arbitration author differs from the approved verified author"
                );
            }
            author
        }
        None => {
            super::recovery::resolve_review_author_for_task(dir, head, harness, author_override)?
        }
    };
    ensure_identity(&author, "author")?;
    Ok(author)
}

pub(in crate::core::implementation::code_review) fn verified_approved_resume_author(
    dir: &std::path::Path,
    state: &Implementation,
    lifecycle_task: Option<&crate::core::lifecycle::TaskRecord>,
    runner: &Runner,
) -> anyhow::Result<Option<ReviewExecutionIdentity>> {
    let head = state.verified_head.as_deref().ok_or_else(|| {
        anyhow::anyhow!("Independent code review is blocked: verified task head is missing")
    })?;
    let task_uid = state.task_uid.as_deref().ok_or_else(|| {
        anyhow::anyhow!("Independent code review is blocked: stable task identity is missing")
    })?;
    let feature_id = state
        .ticket_text
        .lines()
        .find_map(|line| line.strip_prefix("Feature: "))
        .and_then(|value| {
            crate::core::workflow::feature_ids_in(value)
                .into_iter()
                .next()
        })
        .ok_or_else(|| {
            anyhow::anyhow!("Independent code review is blocked: feature identity is missing")
        })?;
    anyhow::ensure!(
        super::super::git_head(runner, &state.task_repository)? == head,
        "Independent code review is blocked: task clone head changed after verification"
    );
    anyhow::ensure!(
        runner
            .git(&state.task_repository, &["status", "--porcelain"])?
            .trim()
            .is_empty(),
        "Independent code review is blocked: task clone has uncommitted changes outside the immutable diff"
    );
    let frozen_diff = super::super::subject::load_frozen_diff(dir, state, head, runner)?;
    let prior_receipt = super::super::load_receipt(dir, task_uid)?;
    resume_approved_author_if_current(
        dir,
        head,
        task_uid,
        &feature_id,
        &frozen_diff.hash,
        lifecycle_task,
        prior_receipt.as_ref(),
        None,
    )
}
