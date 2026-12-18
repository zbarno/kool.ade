use super::*;

pub(super) fn existing_review_attempt_ids(
    lifecycle_task: Option<&crate::core::lifecycle::TaskRecord>,
    prior_receipt: Option<&CodeReviewReceiptV1>,
    feature_id: &str,
    retry_proof: Option<&super::super::ReviewUnableRetryProof>,
) -> Vec<String> {
    let Some(task) = lifecycle_task else {
        return Vec::new();
    };
    let pending_negative_gate_uid = prior_receipt
        .filter(|receipt| super::super::has_recorded_failed_review_gate(task, receipt))
        .and(task.code_review.as_ref())
        .map(|gate| gate.receipt_uid.as_str());
    let resumed_approved_gate_uid = prior_receipt.and_then(|receipt| {
        super::approved_resume::persisted_approved_gate_uid(task, receipt, feature_id)
    });
    let evidence_retry_predecessor_uid = prior_receipt
        .filter(|_| resumed_approved_gate_uid.is_some())
        .and_then(|receipt| evidence_retry_predecessor_uid(task, receipt));
    let retry_predecessor_uid = prior_receipt
        .zip(retry_proof)
        .filter(|(receipt, proof)| {
            super::approved_resume::retry_proof_matches_repairing_approval(
                task, receipt, proof, feature_id,
            )
        })
        .map(|(_, proof)| proof.prior_lifecycle_receipt_uid.as_str());
    task.review_history
        .iter()
        .filter(|receipt| Some(receipt.receipt_uid.as_str()) != pending_negative_gate_uid)
        .filter(|receipt| {
            Some(receipt.receipt_uid.as_str()) != resumed_approved_gate_uid.as_deref()
        })
        .filter(|receipt| {
            Some(receipt.receipt_uid.as_str()) != evidence_retry_predecessor_uid.as_deref()
        })
        .filter(|receipt| Some(receipt.receipt_uid.as_str()) != retry_predecessor_uid)
        .map(|receipt| receipt.receipt_uid.clone())
        .collect()
}

fn evidence_retry_predecessor_uid(
    task: &crate::core::lifecycle::TaskRecord,
    receipt: &CodeReviewReceiptV1,
) -> Option<String> {
    let gate = task.code_review.as_ref()?;
    if !has_matching_verification_evidence(
        &receipt.review_evidence_sha256,
        &receipt.evidence_ids,
        &gate.evidence_refs,
    ) {
        return None;
    }
    let predecessor = task
        .review_history
        .get(task.review_history.len().checked_sub(2)?)?;
    (predecessor.decision == crate::core::lifecycle::GateDecision::ChangesRequested
        && predecessor.actor == crate::core::lifecycle::GateActor::IndependentReviewer
        && predecessor.subject_uid == task.task_uid
        && predecessor.subject_sha256 == receipt.diff_hash
        && predecessor.author_run_id.as_deref() == Some(receipt.author_run_id.as_str())
        && predecessor.author_session_id.as_deref() == Some(receipt.author_session_id.as_str()))
    .then(|| predecessor.receipt_uid.clone())
}

fn has_matching_verification_evidence(
    verification_sha256: &str,
    evidence_ids: &[String],
    gate_evidence_refs: &[String],
) -> bool {
    verification_sha256.len() == 64
        && evidence_ids
            .iter()
            .any(|id| id == "application-verification-results-v1")
        && gate_evidence_refs.contains(&format!("verification-sha256:{verification_sha256}"))
}

#[cfg(test)]
#[path = "attempts/tests.rs"]
mod tests;
