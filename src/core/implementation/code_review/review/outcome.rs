use super::super::{digest, receipt::CodeReviewReceiptV1};
use std::path::Path;

#[derive(Clone, Debug)]
pub(in crate::core::implementation) struct VerifiedReviewProof {
    pub(in crate::core::implementation) lifecycle_binding:
        Option<super::binding::ReviewLifecycleBinding>,
    pub(in crate::core::implementation) receipt_sha256: String,
    pub(in crate::core::implementation) task_uid: String,
    pub(in crate::core::implementation) subject_hash: String,
    pub(in crate::core::implementation) head_sha: String,
    pub(in crate::core::implementation) diff_hash: String,
    pub(in crate::core::implementation) author_run_id: String,
    pub(in crate::core::implementation) author_session_id: String,
}

#[derive(Debug)]
pub(in crate::core::implementation) struct VerifiedReviewOutcome {
    pub(in crate::core::implementation) proof: VerifiedReviewProof,
    pub(in crate::core::implementation) verdict: anyhow::Result<()>,
}

pub(super) fn validated_review_proof(
    dir: &Path,
    receipt: &CodeReviewReceiptV1,
) -> anyhow::Result<VerifiedReviewProof> {
    let (on_disk, bytes) = super::super::receipt::load_receipt_with_bytes(dir, &receipt.task_uid)?
        .ok_or_else(|| anyhow::anyhow!("validated CodeReviewer receipt disappeared"))?;
    anyhow::ensure!(
        serde_json::to_value(&on_disk)? == serde_json::to_value(receipt)?,
        "CodeReviewer receipt changed while its validated outcome was being bound"
    );
    Ok(verified_review_proof(receipt, &bytes))
}

pub(super) fn verified_review_proof(
    receipt: &CodeReviewReceiptV1,
    bytes: &[u8],
) -> VerifiedReviewProof {
    VerifiedReviewProof {
        lifecycle_binding: None,
        receipt_sha256: digest(bytes),
        task_uid: receipt.task_uid.clone(),
        subject_hash: receipt.subject_hash.clone(),
        head_sha: receipt.head_sha.clone(),
        diff_hash: receipt.diff_hash.clone(),
        author_run_id: receipt.author_run_id.clone(),
        author_session_id: receipt.author_session_id.clone(),
    }
}
