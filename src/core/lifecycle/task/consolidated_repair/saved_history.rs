use super::super::{ConsolidatedRepairAuthorizationV1, MAX_REPAIR_ATTEMPTS, MAX_REVIEW_ATTEMPTS};
use crate::core::lifecycle::types::{GateActor, GateDecision, is_sha256, is_uuid};

impl super::super::TaskRecord {
    pub(in crate::core::lifecycle::task) fn valid_saved_consolidated_repair_history(
        &self,
        authorization: &ConsolidatedRepairAuthorizationV1,
    ) -> bool {
        let prior = &authorization.prior_review_bindings;
        let attempts = self.repair_attempts as usize;
        let base_attempts = MAX_REPAIR_ATTEMPTS as usize + prior.len();
        let review_binding_matches = self.code_review.as_ref().is_some_and(|review| {
            review.receipt_uid == authorization.review_receipt_uid
                && review.subject_uid == self.task_uid
                && review.subject_sha256 == authorization.review_diff_sha256
                && review.actor == GateActor::IndependentReviewer
                && review.decision == GateDecision::ChangesRequested
                && self
                    .review_history
                    .last()
                    .is_some_and(|last| last.receipt_uid == authorization.review_receipt_uid)
                && self.implementation_sha256.as_deref()
                    == Some(authorization.review_diff_sha256.as_str())
                && self.reviewed_code_subject_sha256.as_deref()
                    == Some(authorization.review_subject_sha256.as_str())
                && self.reviewed_code_head_sha.as_deref()
                    == Some(authorization.reviewed_head_sha.as_str())
        });
        let proof_recovery = self.corrective_plan.as_ref().is_some_and(|plan| {
            plan.failed_checklist.as_ref().is_some_and(|failed| {
                failed.prior_plan.failed_checklist.is_some()
                    && failed
                        .prior_plan
                        .failed_checklist
                        .as_ref()
                        .is_some_and(|prior| prior.prior_plan.failed_checklist.is_none())
            })
        });
        let max_prior_bindings = MAX_REVIEW_ATTEMPTS + usize::from(proof_recovery);
        prior.len() <= max_prior_bindings
            && attempts >= base_attempts
            && attempts <= base_attempts + authorization.consumed as usize
            && (authorization.consumed && attempts > base_attempts || review_binding_matches)
            && !prior.iter().any(|binding| {
                !is_uuid(&binding.review_receipt_uid)
                    || !is_sha256(&binding.review_subject_sha256)
                    || !is_sha256(&binding.review_diff_sha256)
                    || !crate::core::lifecycle::types::is_git_oid(&binding.reviewed_head_sha)
                    || binding.review_receipt_uid == authorization.review_receipt_uid
                    || binding.review_subject_sha256 == authorization.review_subject_sha256
                    || binding.review_diff_sha256 == authorization.review_diff_sha256
                    || binding.reviewed_head_sha == authorization.reviewed_head_sha
                    || !self.review_history.iter().any(|review| {
                        review.receipt_uid == binding.review_receipt_uid
                            && review.subject_sha256 == binding.review_diff_sha256
                            && review.actor == GateActor::IndependentReviewer
                            && review.decision == GateDecision::ChangesRequested
                    })
            })
            && !prior.iter().enumerate().any(|(index, binding)| {
                prior[..index].iter().any(|other| {
                    other.review_receipt_uid == binding.review_receipt_uid
                        || other.review_subject_sha256 == binding.review_subject_sha256
                        || other.review_diff_sha256 == binding.review_diff_sha256
                        || other.reviewed_head_sha == binding.reviewed_head_sha
                })
            })
    }
}
