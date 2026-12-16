use super::*;

pub(super) fn resolve_review_author_for_task(
    dir: &Path,
    head: &str,
    harness: &dyn AiHarness,
    author_override: Option<&ReviewExecutionIdentity>,
) -> anyhow::Result<ReviewExecutionIdentity> {
    super::resolve_review_author(dir, head, harness, author_override)
}

pub(in crate::core::implementation) fn validated_review_unable_retry_proof(
    dir: &Path,
    state: &Implementation,
    prior: &CodeReviewReceiptV1,
    lifecycle_task_uid: &str,
) -> anyhow::Result<Option<super::super::ReviewUnableRetryProof>> {
    let task_uid = state.task_uid.as_deref().ok_or_else(|| {
        anyhow::anyhow!("CodeReviewer recovery is blocked: stable task identity is missing")
    })?;
    let head = state.verified_head.as_deref().ok_or_else(|| {
        anyhow::anyhow!("CodeReviewer recovery is blocked: verified task head is missing")
    })?;
    let author = ReviewExecutionIdentity {
        execution_id: prior.author_run_id.clone(),
        session_id: prior.author_session_id.clone(),
        runtime_qa_screenshot_review: None,
    };
    let report = author_identity::load_bound_verified_report(dir, head, Some(&author))?;
    let Some(verification) = evidence::from_bound_report(task_uid, head, &report)? else {
        return Ok(None);
    };
    let verification_sha256 = evidence::retry_evidence_hash(Some(&verification))?;
    if !prior.review_evidence_sha256.is_empty()
        && prior.review_evidence_sha256 == verification_sha256
    {
        return Ok(None);
    }
    Ok(Some(super::super::ReviewUnableRetryProof {
        prior_receipt_sha256: super::super::digest(&serde_json::to_vec(prior)?),
        prior_lifecycle_receipt_uid: uuid::Uuid::new_v5(
            &uuid::Uuid::parse_str(lifecycle_task_uid)?,
            format!(
                "code-review-receipt:v1:{}:{}",
                prior.subject_hash, prior.reviewer_run_id
            )
            .as_bytes(),
        )
        .hyphenated()
        .to_string(),
        prior_subject_sha256: prior.subject_hash.clone(),
        head_sha: prior.head_sha.clone(),
        diff_sha256: prior.diff_hash.clone(),
        author_run_id: prior.author_run_id.clone(),
        author_session_id: prior.author_session_id.clone(),
        reviewer_run_id: prior.reviewer_run_id.clone(),
        reviewer_session_id: prior.reviewer_session_id.clone(),
        prior_findings_count: prior.verdict.findings.len(),
        verification_sha256,
    }))
}

pub(in crate::core::implementation::code_review) fn validate_author_report_binding(
    dir: &Path,
    head: &str,
    author: &ReviewExecutionIdentity,
) -> anyhow::Result<()> {
    author_identity::load_bound_verified_report(dir, head, Some(author)).map(|_| ())
}
