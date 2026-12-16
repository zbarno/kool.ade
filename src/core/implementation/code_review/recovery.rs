use super::*;
use sha2::Digest as _;

const RETRY_PRIOR_RECEIPT_FILE: &str = "code-review-retry-prior-v1.json";

mod direction;
pub(in crate::core::implementation) use direction::has_fresh_explicit_direction;

#[derive(Clone, Debug)]
pub(in crate::core::implementation) struct ReviewUnableRetryProof {
    pub(super) prior_receipt_sha256: String,
    pub(super) prior_lifecycle_receipt_uid: String,
    pub(super) prior_subject_sha256: String,
    pub(super) head_sha: String,
    pub(super) diff_sha256: String,
    pub(super) author_run_id: String,
    pub(super) author_session_id: String,
    pub(super) reviewer_run_id: String,
    pub(super) reviewer_session_id: String,
    pub(super) prior_findings_count: usize,
    pub(super) verification_sha256: String,
}

pub(in crate::core::implementation) fn resume_review_unable_without_verification(
    planning_store: &crate::artifacts::planning_store::PlanningStore,
    dir: &Path,
    state: &Implementation,
    runner: &Runner,
) -> anyhow::Result<Option<ReviewUnableRetryProof>> {
    let Some(task_uid) = state.task_uid.as_deref() else {
        return Ok(None);
    };
    let lifecycle = crate::core::lifecycle::LifecycleStore::new(planning_store);
    let Some(task) = lifecycle.task_for_planning_item(task_uid)? else {
        return Ok(None);
    };
    if task.phase != crate::core::lifecycle::TaskPhase::Repairing {
        clear_retry_prior_receipt(dir)?;
        return Ok(None);
    }
    let Some(current_receipt) = load_receipt(dir, task_uid)? else {
        return Ok(None);
    };
    let prior = load_retry_prior_receipt(dir, task_uid)?
        .or_else(|| is_pure_review_unable(&current_receipt).then_some(current_receipt.clone()));
    let Some(receipt) = prior else {
        return Ok(None);
    };
    if !is_pure_review_unable(&receipt)
        || state.verified_head.as_deref() != Some(receipt.head_sha.as_str())
        || task.reviewed_code_head_sha.as_deref() != Some(receipt.head_sha.as_str())
        || task.implementation_sha256.as_deref() != Some(receipt.diff_hash.as_str())
        || !skip_recorded_failed_review_retry(&task, &receipt)
    {
        return Ok(None);
    }
    if !task_spec_matches_state(&task, state)? {
        return Ok(None);
    }
    review::validate_review_retry_inputs(dir, state, runner)?;
    let Some(proof) =
        review::validated_review_unable_retry_proof(dir, state, &receipt, &task.task_uid)?
    else {
        return Ok(None);
    };
    if current_receipt.subject_hash != receipt.subject_hash {
        if !(current_receipt.head_sha == proof.head_sha
            && current_receipt.diff_hash == proof.diff_sha256
            && current_receipt.author_run_id == proof.author_run_id
            && current_receipt.author_session_id == proof.author_session_id
            && current_receipt.subject_hash != proof.prior_subject_sha256
            && current_receipt.reviewer_run_id != proof.reviewer_run_id
            && current_receipt.reviewer_session_id != proof.reviewer_session_id
            && current_receipt.review_evidence_sha256 == proof.verification_sha256)
        {
            return Ok(None);
        }
    } else {
        save_retry_prior_receipt(dir, &receipt)?;
    }
    Ok(Some(proof))
}

pub(in crate::core::implementation) fn task_spec_matches_state(
    task: &crate::core::lifecycle::TaskRecord,
    state: &Implementation,
) -> anyhow::Result<bool> {
    let expected = format!(
        "{:x}",
        sha2::Sha256::digest(serde_json::to_vec(&(
            1_u16,
            task.approved_plan_sha256.as_str(),
            state.ticket_text.as_str()
        ))?)
    );
    Ok(task.task_spec_sha256.as_deref() == Some(expected.as_str()))
}

fn is_pure_review_unable(receipt: &CodeReviewReceiptV1) -> bool {
    receipt.verdict.outcome == Some(crate::harness::prompt_catalog::ReviewOutcomeV1::ReviewUnable)
        && receipt.verdict.findings.is_empty()
}

fn load_retry_prior_receipt(
    dir: &Path,
    task_uid: &str,
) -> anyhow::Result<Option<CodeReviewReceiptV1>> {
    let path = dir.join(RETRY_PRIOR_RECEIPT_FILE);
    let metadata = match fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    anyhow::ensure!(
        metadata.is_file() && !metadata.file_type().is_symlink() && metadata.len() <= 1024 * 1024,
        "CodeReviewer retry prior receipt is invalid"
    );
    let receipt: CodeReviewReceiptV1 = serde_json::from_slice(&fs::read(path)?)?;
    anyhow::ensure!(
        receipt.task_uid == task_uid,
        "retry prior receipt belongs to another task"
    );
    super::validate_receipt(&receipt)?;
    Ok(Some(receipt))
}

fn save_retry_prior_receipt(dir: &Path, receipt: &CodeReviewReceiptV1) -> anyhow::Result<()> {
    if let Some(existing) = load_retry_prior_receipt(dir, &receipt.task_uid)? {
        anyhow::ensure!(
            super::digest(&serde_json::to_vec(&existing)?)
                == super::digest(&serde_json::to_vec(receipt)?),
            "CodeReviewer retry prior receipt changed during recovery"
        );
        return Ok(());
    }
    crate::artifacts::atomic_write_bytes(
        &dir.join(RETRY_PRIOR_RECEIPT_FILE),
        &serde_json::to_vec(receipt)?,
    )?;
    Ok(())
}

pub(super) fn clear_retry_prior_receipt(dir: &Path) -> anyhow::Result<()> {
    match fs::remove_file(dir.join(RETRY_PRIOR_RECEIPT_FILE)) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

#[cfg(test)]
#[test]
fn prior_receipt_backup_survives_primary_replacement_until_cleared() {
    let dir = tempfile::tempdir().unwrap();
    let prior = super::tests::receipt();
    save_retry_prior_receipt(dir.path(), &prior).unwrap();
    let mut replacement = prior.clone();
    replacement.subject_hash = "f".repeat(64);
    replacement.verdict.subject_hash = replacement.subject_hash.clone();
    std::fs::write(
        dir.path().join(super::RECEIPT_FILE),
        serde_json::to_vec(&replacement).unwrap(),
    )
    .unwrap();

    let saved = load_retry_prior_receipt(dir.path(), &prior.task_uid)
        .unwrap()
        .unwrap();
    assert_eq!(
        super::digest(&serde_json::to_vec(&saved).unwrap()),
        super::digest(&serde_json::to_vec(&prior).unwrap())
    );
    clear_retry_prior_receipt(dir.path()).unwrap();
    assert!(
        load_retry_prior_receipt(dir.path(), &prior.task_uid)
            .unwrap()
            .is_none()
    );
}
