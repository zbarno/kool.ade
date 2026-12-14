use crate::core::lifecycle::{
    GateActor, GateDecision, GateReceipt, QaExecutionStatusV1, TaskRecord, types::is_sha256,
};
use sha2::{Digest as _, Sha256};

impl TaskRecord {
    pub(super) fn valid_corrected_proposal_retry(
        &self,
        current_spec_sha256: &str,
        proposal_sha256: &str,
    ) -> bool {
        let Some(proposal_json) = self.spec_reconciliation_proposal_json.as_deref() else {
            return false;
        };
        self.phase == crate::core::lifecycle::TaskPhase::AwaitingSpecReconciliation
            && self.pr_work_item_uid.is_none()
            && self.spec_reconciliation.is_none()
            && self.spec_reconciliation_blocker.is_some()
            && self.spec_reconciliation_spec_sha256.as_deref() == Some(current_spec_sha256)
            && self.spec_reconciliation_proposal_sha256.as_deref() == Some(proposal_sha256)
            && is_sha256(current_spec_sha256)
            && is_sha256(proposal_sha256)
            && format!("{:x}", Sha256::digest(proposal_json.as_bytes())) == proposal_sha256
            && serde_json::from_str::<crate::harness::prompt_catalog::SpecDeltaV1>(proposal_json)
                .is_ok()
            && self.reviewed_code_head_sha.is_some()
            && self.reviewed_code_subject_sha256.is_some()
            && self.runtime_qa.as_ref().is_some_and(|receipt| {
                receipt.decision == crate::core::lifecycle::GateDecision::Approved
                    && Some(receipt.subject_sha256.as_str())
                        == self.implementation_sha256.as_deref()
            })
    }

    pub(super) fn valid_spec_receipt(&self, receipt: &GateReceipt) -> bool {
        self.implementation_sha256.as_deref() == Some(receipt.subject_sha256.as_str())
            && receipt.subject_uid == self.task_uid
            && receipt.actor == GateActor::ApplicationPolicy
            && receipt.decision == GateDecision::Approved
            && receipt.validate().is_ok()
    }

    pub(super) fn valid_spec_blocker(
        &self,
        reason: &str,
        proposal_sha256: &str,
        spec_sha256: &str,
    ) -> bool {
        !reason.trim().is_empty()
            && reason.len() <= 4096
            && is_sha256(proposal_sha256)
            && is_sha256(spec_sha256)
            && self
                .qa_execution
                .as_ref()
                .is_some_and(|state| state.status == QaExecutionStatusV1::Completed)
            && self.runtime_qa.as_ref().is_some_and(|receipt| {
                receipt.decision == GateDecision::Approved
                    && Some(receipt.subject_sha256.as_str())
                        == self.implementation_sha256.as_deref()
            })
    }

    pub(super) fn valid_size_preflight_retry(
        &self,
        current_spec_sha256: &str,
        blocker_sha256: &str,
    ) -> bool {
        let Some(reason) = self.spec_reconciliation_blocker.as_deref() else {
            return false;
        };
        let digest_reason = reason
            .strip_prefix("SpecReconciler did not complete: ")
            .unwrap_or(reason);
        let reason_sha256 = format!("{:x}", Sha256::digest(digest_reason.as_bytes()));
        self.phase == crate::core::lifecycle::TaskPhase::AwaitingSpecReconciliation
            && is_sha256(current_spec_sha256)
            && is_sha256(blocker_sha256)
            && self.spec_reconciliation_spec_sha256.as_deref() == Some(current_spec_sha256)
            && self.spec_reconciliation_proposal_sha256.as_deref() == Some(blocker_sha256)
            && blocker_sha256 == reason_sha256.as_str()
            && self.spec_reconciliation_proposal_json.is_none()
            && (matches!(
                reason,
                "approved-plan evidence exceeds the SpecReconciler prompt limit"
                    | "approved-task evidence exceeds the SpecReconciler prompt limit"
                    | "independent-code-review evidence exceeds the SpecReconciler prompt limit"
                    | "persisted-runtime-qa evidence exceeds the SpecReconciler prompt limit"
                    | "current-product-specification evidence exceeds the SpecReconciler prompt limit"
                    | "provider-reported-pr-state-not-current-checkout evidence exceeds the SpecReconciler prompt limit"
            ) || reason.starts_with("SpecReconciler did not complete: ")
                && digest_reason
                    == "unknown field `schema_version`, expected `deltas` at line 2 column 18")
    }
}
