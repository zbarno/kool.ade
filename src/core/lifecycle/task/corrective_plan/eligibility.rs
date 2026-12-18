use super::super::{
    MAX_REPAIR_ATTEMPTS, MAX_REVIEW_ATTEMPTS, QaExecutionStatusV1, TaskPhase, TaskRecord,
};
use crate::core::lifecycle::types::{is_git_oid, is_sha256};

impl TaskRecord {
    /// Whether the terminal recovery control may be offered before an operator
    /// submits a new durable decision and checklist.
    pub fn can_offer_corrective_plan(&self) -> bool {
        self.corrective_plan_base_is_eligible()
    }

    pub(in crate::core::lifecycle::task) fn corrective_plan_base_is_eligible(&self) -> bool {
        let Some(prior) = self.consolidated_repair.as_ref() else {
            return false;
        };
        let Some(qa) = self.qa_correction_authorization.as_ref() else {
            return false;
        };
        let Some(review) = self.code_review.as_ref() else {
            return false;
        };
        let Some(next_attempt) = self.repair_attempts.checked_add(1) else {
            return false;
        };
        let max_attempts = MAX_REVIEW_ATTEMPTS - 1 + MAX_REPAIR_ATTEMPTS as usize + 1;
        self.validate().is_ok()
            && self.phase == TaskPhase::Repairing
            && self.corrective_plan.is_none()
            && self.review_history.len() == self.max_review_history()
            && self.review_history.len() < self.max_review_history() + 1
            && next_attempt as usize <= max_attempts
            && self.repair_attempts as usize
                == MAX_REVIEW_ATTEMPTS - 1 + MAX_REPAIR_ATTEMPTS as usize
            && self.revision <= u64::MAX - 5
            && prior.consumed
            && prior.task_uid == self.task_uid
            && prior.approved_plan_sha256 == self.approved_plan_sha256
            && prior.authorized_at_revision > qa.authorized_at_revision
            && self.valid_saved_consolidated_repair_history(prior)
            && self.qa_correction_anchor_is_valid(qa)
            && qa.well_formed()
            && qa.task_uid == self.task_uid
            && qa.approved_plan_sha256 == self.approved_plan_sha256
            && self.implementation_sha256.as_deref() == Some(review.subject_sha256.as_str())
            && self
                .reviewed_code_head_sha
                .as_deref()
                .is_some_and(is_git_oid)
            && self
                .reviewed_code_subject_sha256
                .as_deref()
                .is_some_and(is_sha256)
            && self
                .review_history
                .last()
                .is_some_and(|last| review == last)
            && review.subject_uid == self.task_uid
            && review.actor == crate::core::lifecycle::GateActor::IndependentReviewer
            && review.decision == crate::core::lifecycle::GateDecision::ChangesRequested
            && review.validate().is_ok()
            && review.prompt_role().is_some_and(is_code_reviewer)
            && review.receipt_uid != prior.review_receipt_uid
            && review.recorded_at_unix_ms > prior.direction_created_at_unix_ms
            && review.subject_sha256 != prior.review_diff_sha256
            && review.subject_sha256 != qa.reviewed_diff_sha256
            && self.reviewed_code_subject_sha256.as_deref()
                != Some(prior.review_subject_sha256.as_str())
            && self.reviewed_code_subject_sha256.as_deref()
                != Some(qa.review_subject_sha256.as_str())
            && self.reviewed_code_head_sha.as_deref() != Some(prior.reviewed_head_sha.as_str())
            && self.reviewed_code_head_sha.as_deref() != Some(qa.reviewed_head_sha.as_str())
            && self
                .review_history
                .iter()
                .find(|receipt| receipt.receipt_uid == qa.review_receipt_uid)
                .is_some_and(|qa_review| {
                    review.reviewer_run_id != qa_review.reviewer_run_id
                        && review.reviewer_session_id != qa_review.reviewer_session_id
                })
            && self.review_history[..self.review_history.len() - 1]
                .iter()
                .all(|previous| {
                    previous.subject_sha256 != review.subject_sha256
                        && previous.reviewer_run_id != review.reviewer_run_id
                        && previous.reviewer_session_id != review.reviewer_session_id
                })
            && prior.prior_review_bindings.iter().all(|binding| {
                review.receipt_uid != binding.review_receipt_uid
                    && review.subject_sha256 != binding.review_diff_sha256
                    && self.reviewed_code_subject_sha256.as_deref()
                        != Some(binding.review_subject_sha256.as_str())
                    && self.reviewed_code_head_sha.as_deref()
                        != Some(binding.reviewed_head_sha.as_str())
            })
            && !self
                .qa_execution
                .as_ref()
                .is_some_and(|execution| execution.status == QaExecutionStatusV1::Running)
            && !self.can_receive_consolidated_repair_approval()
    }
}

pub(super) fn is_code_reviewer(role: crate::harness::prompt_catalog::PromptRole) -> bool {
    matches!(
        role,
        crate::harness::prompt_catalog::PromptRole::CodeReviewer
            | crate::harness::prompt_catalog::PromptRole::CodeReviewerV3
            | crate::harness::prompt_catalog::PromptRole::CodeReviewerV2
            | crate::harness::prompt_catalog::PromptRole::CodeReviewerV1
    )
}
