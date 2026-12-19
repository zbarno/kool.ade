mod adoption;
use super::CorrectivePlanV1;
use crate::core::lifecycle::{GateActor, GateDecision, TaskPhase, TaskRecord};

impl TaskRecord {
    /// Checks a proposed recovery against the persisted active direction and
    /// pairs derived from the durable independent review receipt. Persistence
    /// remains reserved for the dedicated transactional store path.
    pub fn can_propose_failed_checklist_remediation(
        &self,
        proposal: &CorrectivePlanV1,
        validated_failed_pairs: &[super::FailedChecklistFindingBindingV1],
        prior_direction: &crate::core::planning_work::TaskDecisionRecordV1,
    ) -> bool {
        let Some(current) = self.corrective_plan.as_ref() else {
            return false;
        };
        let Some(failed) = proposal.failed_checklist.as_ref() else {
            return false;
        };
        let Some(grant) = self.consolidated_repair.as_ref() else {
            return false;
        };
        let Some(review) = self.code_review.as_ref() else {
            return false;
        };
        let proof_recovery = failed.prior_plan.failed_checklist.is_some()
            && failed
                .prior_plan
                .failed_checklist
                .as_ref()
                .is_some_and(|prior| prior.prior_plan.failed_checklist.is_none());
        let mut expected_bindings = grant.prior_review_bindings.clone();
        expected_bindings.push(super::super::ConsolidatedRepairReviewBindingV1 {
            review_receipt_uid: grant.review_receipt_uid.clone(),
            review_subject_sha256: grant.review_subject_sha256.clone(),
            review_diff_sha256: grant.review_diff_sha256.clone(),
            reviewed_head_sha: grant.reviewed_head_sha.clone(),
        });
        let fresh_rejection = self.review_history.last().is_some_and(|last| {
            last == review
                && review.actor == GateActor::IndependentReviewer
                && review.decision == GateDecision::ChangesRequested
                && review.subject_uid == self.task_uid
                && review.validate().is_ok()
                && review
                    .prompt_role()
                    .is_some_and(super::eligibility::is_code_reviewer)
        });
        self.validate().is_ok()
            && proposal.well_formed()
            && self.phase == TaskPhase::Repairing
            && (current.failed_checklist.is_none() || proof_recovery)
            && self.review_history.len() == self.max_review_history()
            && failed.prior_plan.as_ref() == current
            && proposal.prior_grant == *grant
            && proposal.decision_uid == failed.revised_decision_uid
            && proposal.prior_review_bindings == expected_bindings
            && super::failed_checklist::revised_items_match(failed, &proposal.items)
            && proposal.rejected_receipt_uid == failed.rejected_receipt_uid
            && proposal.rejected_head_sha == failed.rejected_head_sha
            && proposal.rejected_diff_sha256 == failed.rejected_diff_sha256
            && proposal.rejected_subject_sha256 == failed.rejected_subject_sha256
            && proposal.blocking_finding_ids == failed.blocking_finding_ids
            && prior_direction_matches(self, current, prior_direction)
            && grant.consumed
            && grant
                .corrective_plan
                .as_ref()
                .is_some_and(|anchor| anchor.well_formed())
            && grant.direction_decision_uid == current.decision_uid
            && grant.source_message_id == current.source_message_id
            && grant.source_context_sha256 == current.source_context_sha256
            && grant.direction_sha256 == current.direction_sha256
            && grant.task_uid == self.task_uid
            && grant.approved_plan_sha256 == self.approved_plan_sha256
            && fresh_rejection
            && review.recorded_at_unix_ms > grant.direction_created_at_unix_ms
            && self.review_history[..self.review_history.len().saturating_sub(1)]
                .iter()
                .all(|prior| prior.recorded_at_unix_ms < review.recorded_at_unix_ms)
            && failed.rejected_receipt_uid == review.receipt_uid
            && failed.rejected_head_sha == self.reviewed_code_head_sha.clone().unwrap_or_default()
            && failed.rejected_diff_sha256 == self.implementation_sha256.clone().unwrap_or_default()
            && failed.rejected_subject_sha256
                == self
                    .reviewed_code_subject_sha256
                    .clone()
                    .unwrap_or_default()
            && proposal.rejected_receipt_uid != current.rejected_receipt_uid
            && proposal.rejected_diff_sha256 != current.rejected_diff_sha256
            && proposal.rejected_head_sha != current.rejected_head_sha
            && proposal.rejected_subject_sha256 != current.rejected_subject_sha256
            && failed.bindings.as_slice() == validated_failed_pairs
            && review
                .evidence_refs
                .iter()
                .any(|reference| reference == "review-checklist-evidence:v1")
            && review
                .evidence_refs
                .iter()
                .any(|reference| reference == "checklist-test-bindings-v1")
            && review.evidence_refs.iter().any(|reference| {
                reference == &format!("review-receipt-sha256:{}", failed.review_receipt_sha256)
            })
            && self
                .review_history
                .iter()
                .all(|prior| prior.receipt_uid != failed.rejected_receipt_uid || prior == review)
            && self.corrective_plan_is_valid()
            && review.reviewer_run_id.as_ref().is_some_and(|run| {
                self.review_history[..self.review_history.len().saturating_sub(1)]
                    .iter()
                    .all(|prior| prior.reviewer_run_id.as_ref() != Some(run))
            })
            && review.reviewer_session_id.as_ref().is_some_and(|session| {
                self.review_history[..self.review_history.len().saturating_sub(1)]
                    .iter()
                    .all(|prior| prior.reviewer_session_id.as_ref() != Some(session))
            })
    }
}

fn prior_direction_matches(
    task: &TaskRecord,
    plan: &CorrectivePlanV1,
    direction: &crate::core::planning_work::TaskDecisionRecordV1,
) -> bool {
    let Some(grant) = task.consolidated_repair.as_ref() else {
        return false;
    };
    direction.validate().is_ok()
        && direction.status == crate::core::planning_work::TaskDecisionStatusV1::Active
        && direction.decision_uid == plan.decision_uid
        && direction.task_uid == task.task_uid
        && direction.feature_uid == task.feature_uid
        && direction.created_revision == grant.direction_revision
        && direction.created_at_unix_ms == grant.direction_created_at_unix_ms
        && direction.task_spec_sha256 == plan.task_spec_sha256
        && direction.approved_plan_sha256 == plan.approved_plan_sha256
        && direction.affected_requirement_ids == task.approved_requirement_ids
        && direction.source_message_id == plan.source_message_id
        && direction.source_context_sha256 == plan.source_context_sha256
        && direction.authorization_receipt.subject_sha256 == plan.direction_sha256
        && super::CorrectivePlanItemV1::parse_direction(&direction.decision_uid, &direction.text)
            .is_ok_and(|items| items == plan.items)
}
