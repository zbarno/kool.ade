use super::super::support::digest;
use super::*;
use std::time::SystemTime;

pub(super) fn gate_receipt(
    receipt: &CodeReviewReceiptV1,
    lifecycle_task_uid: &str,
    retry_proof: Option<&ReviewUnableRetryProof>,
) -> anyhow::Result<GateReceipt> {
    super::super::validate_receipt(receipt)?;
    let manifest_hash = receipt.prompt.identity_sha256();
    anyhow::ensure!(
        !receipt.evidence_ids.is_empty(),
        "validated CodeReviewer receipt has no evidence references"
    );
    let mut evidence_refs = receipt.evidence_ids.clone();
    if receipt
        .requirements
        .iter()
        .any(|requirement| requirement.starts_with("direction_item="))
        && receipt
            .evidence_ids
            .iter()
            .any(|id| id == "validated-repair-checklist-v1")
    {
        evidence_refs.push("review-checklist-evidence:v1".to_owned());
        evidence_refs.push(format!(
            "review-receipt-sha256:{}",
            digest(&serde_json::to_vec(receipt)?)
        ));
    }
    if retry_proof.is_some() {
        evidence_refs.push(format!(
            "verification-sha256:{}",
            receipt.review_evidence_sha256
        ));
    }
    Ok(GateReceipt {
        receipt_uid: uuid::Uuid::new_v5(
            &uuid::Uuid::parse_str(lifecycle_task_uid)?,
            format!(
                "code-review-receipt:v1:{}:{}",
                receipt.subject_hash, receipt.reviewer_run_id
            )
            .as_bytes(),
        )
        .hyphenated()
        .to_string(),
        subject_uid: lifecycle_task_uid.to_owned(),
        subject_sha256: receipt.diff_hash.clone(),
        actor: GateActor::IndependentReviewer,
        decision: if is_approved_verdict(&receipt.verdict) {
            GateDecision::Approved
        } else {
            GateDecision::ChangesRequested
        },
        recorded_at_unix_ms: SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_err(anyhow::Error::new)?
            .as_millis()
            .try_into()
            .map_err(|_| anyhow::anyhow!("system clock timestamp overflow"))?,
        evidence_refs,
        prompt_sha256: Some(manifest_hash),
        prompt_manifest: Some(receipt.prompt.clone()),
        reviewer_run_id: Some(receipt.reviewer_run_id.clone()),
        author_run_id: Some(receipt.author_run_id.clone()),
        reviewer_session_id: Some(receipt.reviewer_session_id.clone()),
        author_session_id: Some(receipt.author_session_id.clone()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reviewer_receipt_projects_to_exact_lifecycle_task_and_run_identity() {
        let source = super::super::super::tests::receipt();
        let lifecycle_uid = "00000000-0000-4000-8000-000000000009";
        let gate = gate_receipt(&source, lifecycle_uid, None).unwrap();

        assert_eq!(gate.subject_uid, lifecycle_uid);
        assert_eq!(gate.subject_sha256, source.diff_hash);
        assert_eq!(gate.actor, GateActor::IndependentReviewer);
        assert_eq!(gate.decision, GateDecision::Approved);
        assert_eq!(
            gate.reviewer_run_id.as_deref(),
            Some(source.reviewer_run_id.as_str())
        );
        assert_eq!(
            gate.reviewer_session_id.as_deref(),
            Some(source.reviewer_session_id.as_str())
        );
        assert_eq!(
            gate.prompt_role(),
            Some(crate::harness::prompt_catalog::PromptRole::CodeReviewer)
        );
        assert_eq!(
            &gate.evidence_refs[..source.evidence_ids.len()],
            source.evidence_ids
        );
        assert_eq!(gate.evidence_refs.len(), source.evidence_ids.len());
        gate.validate().unwrap();
    }
}
