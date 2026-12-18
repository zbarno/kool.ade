use super::{CorrectivePlanV1, digest};
use crate::core::lifecycle::ConsolidatedRepairAuthorizationV1;

impl super::super::TaskRecord {
    /// Adopt the sole corrective plan after the terminal escalation.
    pub fn can_adopt_corrective_plan(
        &self,
        authorization: &ConsolidatedRepairAuthorizationV1,
        plan: &CorrectivePlanV1,
    ) -> bool {
        if !self.corrective_plan_base_is_eligible() {
            return false;
        }
        let prior = self
            .consolidated_repair
            .as_ref()
            .expect("eligibility checked");
        let Some(anchor) = authorization.corrective_plan.as_ref() else {
            return false;
        };
        let Some(review) = self.code_review.as_ref() else {
            return false;
        };
        let expected_history_hash = digest(&self.review_history);
        let expected_items_hash =
            super::plan_items_sha256(&plan.items, plan.failed_checklist.as_deref());
        plan.well_formed()
            && anchor.well_formed()
            && plan.task_spec_sha256 == self.task_spec_sha256.clone().unwrap_or_default()
            && plan.approved_plan_sha256 == self.approved_plan_sha256
            && plan.rejected_head_sha == self.reviewed_code_head_sha.clone().unwrap_or_default()
            && plan.rejected_diff_sha256 == self.implementation_sha256.clone().unwrap_or_default()
            && plan.rejected_subject_sha256
                == self
                    .reviewed_code_subject_sha256
                    .clone()
                    .unwrap_or_default()
            && plan.rejected_receipt_uid == review.receipt_uid
            && plan.blocking_finding_ids == authorization.blocking_finding_ids
            && plan.prior_review_bindings == {
                let mut expected = prior.prior_review_bindings.clone();
                expected.push(super::super::ConsolidatedRepairReviewBindingV1 {
                    review_receipt_uid: prior.review_receipt_uid.clone(),
                    review_subject_sha256: prior.review_subject_sha256.clone(),
                    review_diff_sha256: prior.review_diff_sha256.clone(),
                    reviewed_head_sha: prior.reviewed_head_sha.clone(),
                });
                expected
            }
            && plan.prior_grant == *prior
            && self
                .review_history
                .last()
                .is_some_and(|last| last == review)
            && authorization.task_uid == self.task_uid
            && authorization.approved_plan_sha256 == self.approved_plan_sha256
            && authorization.authorized_at_revision == self.revision
            && !authorization.consumed
            && authorization.review_receipt_uid == review.receipt_uid
            && authorization.review_diff_sha256 == review.subject_sha256
            && authorization.reviewed_head_sha == plan.rejected_head_sha
            && authorization.review_subject_sha256 == plan.rejected_subject_sha256
            && authorization.direction_decision_uid == plan.decision_uid
            && authorization.direction_decision_uid != prior.direction_decision_uid
            && authorization.source_message_id == plan.source_message_id
            && authorization.source_message_id != prior.source_message_id
            && authorization.source_context_sha256 == plan.source_context_sha256
            && authorization.direction_sha256 == plan.direction_sha256
            && authorization.direction_created_at_unix_ms > review.recorded_at_unix_ms
            && authorization.direction_revision > prior.direction_revision
            && authorization.prior_review_bindings == plan.prior_review_bindings
            && anchor.task_spec_sha256 == plan.task_spec_sha256
            && anchor.prior_grant_decision_uid == prior.direction_decision_uid
            && digest(&plan.prior_grant).as_deref() == Some(anchor.prior_grant_sha256.as_str())
            && expected_history_hash.as_deref() == Some(anchor.review_history_sha256.as_str())
            && anchor.review_history_revision == self.revision
            && expected_items_hash.as_deref() == Some(anchor.plan_items_sha256.as_str())
    }
}
