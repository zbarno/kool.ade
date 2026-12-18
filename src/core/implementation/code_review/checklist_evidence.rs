use super::*;

pub(in crate::core::implementation::code_review) fn aggregate_receipt_matches(
    gate: &crate::core::lifecycle::GateReceipt,
    receipt: &super::CodeReviewReceiptV1,
) -> bool {
    let receipt_marked = receipt
        .requirements
        .iter()
        .any(|requirement| requirement.starts_with("direction_item="))
        && receipt
            .evidence_ids
            .iter()
            .any(|id| id == "validated-repair-checklist-v1");
    let receipt_has_marker = receipt
        .evidence_ids
        .iter()
        .any(|id| id == "validated-repair-checklist-v1");
    let gate_marked = gate.evidence_refs.iter().any(|reference| {
        reference == "validated-repair-checklist-v1"
            || reference == "review-checklist-evidence:v1"
            || reference.starts_with("review-receipt-sha256:")
    });
    if !receipt_has_marker && !gate_marked {
        return true;
    }
    if !receipt_marked || !complete_direction_matrix(receipt) {
        return false;
    }
    let Ok(bytes) = serde_json::to_vec(receipt) else {
        return false;
    };
    gate.evidence_refs
        .iter()
        .any(|reference| reference == "review-checklist-evidence:v1")
        && gate
            .evidence_refs
            .iter()
            .any(|reference| reference == &format!("review-receipt-sha256:{}", digest(&bytes)))
}

pub(super) fn complete_direction_matrix(receipt: &super::CodeReviewReceiptV1) -> bool {
    let mut direction_items = receipt
        .requirements
        .iter()
        .filter_map(|requirement| requirement.strip_prefix("direction_item="));
    let Some(first) = direction_items.next() else {
        return false;
    };
    let Some((decision_uid, first_number)) = first.rsplit_once('/') else {
        return false;
    };
    if uuid::Uuid::parse_str(decision_uid)
        .ok()
        .is_none_or(|uid| uid.hyphenated().to_string() != decision_uid)
        || first_number != "1"
    {
        return false;
    }
    let mut count = 1usize;
    for (index, item) in direction_items.enumerate() {
        let expected = index + 2;
        if item != format!("{decision_uid}/{expected}") {
            return false;
        }
        count += 1;
    }
    (2..=12).contains(&count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::lifecycle::{GateActor, GateDecision, GateReceipt};

    fn checklist_receipt() -> super::super::CodeReviewReceiptV1 {
        let mut receipt = super::super::tests::receipt();
        receipt.requirements.extend([
            "direction_item=00000000-0000-4000-8000-000000000021/1".into(),
            "direction_item=00000000-0000-4000-8000-000000000021/2".into(),
        ]);
        receipt
            .evidence_ids
            .push("validated-repair-checklist-v1".into());
        receipt
    }

    fn gate_for(receipt: &super::super::CodeReviewReceiptV1) -> GateReceipt {
        let bytes = serde_json::to_vec(receipt).unwrap();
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
            evidence_refs.push("review-checklist-evidence:v1".into());
            evidence_refs.push(format!("review-receipt-sha256:{}", digest(&bytes)));
        }
        GateReceipt {
            receipt_uid: "receipt-1".into(),
            subject_uid: receipt.task_uid.clone(),
            subject_sha256: receipt.diff_hash.clone(),
            actor: GateActor::IndependentReviewer,
            decision: GateDecision::Approved,
            recorded_at_unix_ms: 1,
            evidence_refs,
            prompt_sha256: None,
            prompt_manifest: None,
            reviewer_run_id: Some(receipt.reviewer_run_id.clone()),
            author_run_id: Some(receipt.author_run_id.clone()),
            reviewer_session_id: Some(receipt.reviewer_session_id.clone()),
            author_session_id: Some(receipt.author_session_id.clone()),
        }
    }

    #[test]
    fn aggregate_replay_requires_receipt_digest_for_current_checklist() {
        let original = checklist_receipt();
        let gate = gate_for(&original);
        assert!(aggregate_receipt_matches(&gate, &original));

        let mut tampered = original.clone();
        tampered.verdict.coverage[0].requirement = "altered review content".into();
        assert!(!aggregate_receipt_matches(&gate, &tampered));

        let mut stripped = original.clone();
        stripped
            .requirements
            .retain(|requirement| !requirement.starts_with("direction_item="));
        stripped
            .evidence_ids
            .retain(|id| id != "validated-repair-checklist-v1");
        assert!(!aggregate_receipt_matches(&gate, &stripped));

        let mut missing_evidence = gate;
        missing_evidence
            .evidence_refs
            .retain(|reference| reference != "review-checklist-evidence:v1");
        assert!(!aggregate_receipt_matches(&missing_evidence, &original));
    }

    #[test]
    fn aggregate_replay_keeps_historical_non_checklist_approvals_valid() {
        let receipt = super::super::tests::receipt();
        let mut gate = gate_for(&receipt);
        assert!(aggregate_receipt_matches(&gate, &receipt));
        gate.evidence_refs.clear();
        assert!(aggregate_receipt_matches(&gate, &receipt));
    }

    #[test]
    fn aggregate_replay_rejects_legacy_checklist_marker_without_current_matrix() {
        let mut receipt = super::super::tests::receipt();
        receipt
            .evidence_ids
            .push("validated-repair-checklist-v1".into());
        let mut gate = gate_for(&receipt);
        gate.evidence_refs = vec!["validated-repair-checklist-v1".into()];
        assert!(!aggregate_receipt_matches(&gate, &receipt));
    }
}
