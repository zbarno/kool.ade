use crate::core::lifecycle::GateReceipt;

impl super::super::TaskRecord {
    pub(in crate::core::lifecycle::task) fn corrective_dispatch_is_valid(&self) -> bool {
        let Some(plan) = self.corrective_plan.as_ref() else {
            return false;
        };
        let Some(grant) = self.consolidated_repair.as_ref() else {
            return false;
        };
        grant.corrective_plan.as_ref().is_some_and(|anchor| {
            self.corrective_plan_is_valid()
                && plan.well_formed()
                && anchor.well_formed()
                && anchor.task_spec_sha256 == plan.task_spec_sha256
                && grant.direction_decision_uid == plan.decision_uid
                && grant.task_uid == self.task_uid
                && grant.approved_plan_sha256 == self.approved_plan_sha256
                && plan.approved_plan_sha256 == self.approved_plan_sha256
                && grant.source_message_id == plan.source_message_id
                && grant.source_context_sha256 == plan.source_context_sha256
                && grant.direction_sha256 == plan.direction_sha256
                && grant.blocking_finding_ids == plan.blocking_finding_ids
                && grant.prior_review_bindings == plan.prior_review_bindings
                && grant.review_receipt_uid == plan.rejected_receipt_uid
                && grant.review_diff_sha256 == plan.rejected_diff_sha256
                && grant.reviewed_head_sha == plan.rejected_head_sha
                && grant.review_subject_sha256 == plan.rejected_subject_sha256
        })
    }

    pub(in crate::core::lifecycle::task) fn corrective_review_is_fresh(
        &self,
        receipt: &GateReceipt,
        head: &str,
        subject: &str,
    ) -> bool {
        let Some(qa) = self.qa_correction_authorization.as_ref() else {
            return false;
        };
        let Some(grant) = self.consolidated_repair.as_ref() else {
            return false;
        };
        let Some(plan) = self.corrective_plan.as_ref() else {
            return false;
        };
        self.corrective_dispatch_is_valid()
            && grant.consumed
            && self.repair_attempts as usize
                == super::super::MAX_REVIEW_ATTEMPTS
                    + super::super::MAX_REPAIR_ATTEMPTS as usize
                    + usize::from(plan.failed_checklist.is_some())
            && self.review_history.last().is_some_and(|last| {
                last.receipt_uid == plan.rejected_receipt_uid
                    && last.subject_sha256 == plan.rejected_diff_sha256
                    && last.decision == crate::core::lifecycle::GateDecision::ChangesRequested
                    && last.actor == crate::core::lifecycle::GateActor::IndependentReviewer
            })
            && self.review_history.len() < self.max_review_history()
            && self.review_history.iter().all(|prior| {
                receipt.receipt_uid != prior.receipt_uid
                    && receipt.subject_sha256 != prior.subject_sha256
                    && receipt.reviewer_run_id.as_deref() != prior.reviewer_run_id.as_deref()
                    && receipt.reviewer_session_id.as_deref()
                        != prior.reviewer_session_id.as_deref()
            })
            && receipt.receipt_uid != plan.rejected_receipt_uid
            && receipt.subject_sha256 != plan.rejected_diff_sha256
            && head != plan.rejected_head_sha
            && subject != plan.rejected_subject_sha256
            && receipt.subject_sha256 != qa.reviewed_diff_sha256
            && head != qa.reviewed_head_sha
            && subject != qa.review_subject_sha256
            && plan.prior_review_bindings.iter().all(|binding| {
                receipt.receipt_uid != binding.review_receipt_uid
                    && receipt.subject_sha256 != binding.review_diff_sha256
                    && head != binding.reviewed_head_sha
                    && subject != binding.review_subject_sha256
            })
    }
}
