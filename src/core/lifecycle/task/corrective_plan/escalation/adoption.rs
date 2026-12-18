use super::super::{CorrectivePlanV1, FailedChecklistAdoptionEvidence, digest};
use crate::core::lifecycle::{ConsolidatedRepairAuthorizationV1, GateActor, TaskRecord};

impl TaskRecord {
    /// Store-only adoption after the transaction has independently resolved
    /// the active direction and exact failed-item/finding pairs.
    pub(in crate::core::lifecycle) fn adopt_failed_checklist_remediation(
        &mut self,
        expected_revision: u64,
        authorization: ConsolidatedRepairAuthorizationV1,
        plan: CorrectivePlanV1,
        evidence: FailedChecklistAdoptionEvidence<'_>,
        prior_direction: &crate::core::planning_work::TaskDecisionRecordV1,
        revised_direction: &crate::core::planning_work::TaskDecisionRecordV1,
    ) -> Result<(), String> {
        if self.revision != expected_revision || self.revision == u64::MAX {
            return Err("failed-checklist adoption revision is stale or exhausted".into());
        }
        if !self.can_propose_failed_checklist_remediation(
            &plan,
            evidence.validated_failed_pairs,
            prior_direction,
        ) || !authorization_is_well_formed(&authorization)
            || authorization.consumed
            || authorization.corrective_plan.is_none()
            || !is_revised_direction(
                self,
                &plan,
                &authorization,
                prior_direction,
                revised_direction,
            )
            || plan
                .failed_checklist
                .as_ref()
                .is_none_or(|failed| failed.review_receipt_sha256 != evidence.review_receipt_sha256)
            || !authorization_matches_rejection(self, &plan, &authorization)
            || !corrective_anchor_matches(self, &plan, &authorization)
        {
            return Err(
                "failed-checklist adoption is not authorized by the current rejection".into(),
            );
        }
        let mut adopted = self.clone();
        adopted.consolidated_repair = Some(authorization);
        adopted.corrective_plan = Some(plan);
        adopted.revision += 1;
        adopted.validate()?;
        *self = adopted;
        Ok(())
    }
}

fn authorization_is_well_formed(authorization: &ConsolidatedRepairAuthorizationV1) -> bool {
    crate::core::lifecycle::types::is_uuid(&authorization.task_uid)
        && crate::core::lifecycle::types::is_sha256(&authorization.approved_plan_sha256)
        && !authorization.source_message_id.trim().is_empty()
        && authorization.source_message_id.len() <= 128
        && !authorization.source_message_id.contains('\0')
        && crate::core::lifecycle::types::is_sha256(&authorization.source_context_sha256)
        && crate::core::lifecycle::types::is_uuid(&authorization.direction_decision_uid)
        && authorization.direction_revision > 0
        && authorization.direction_created_at_unix_ms > 0
        && crate::core::lifecycle::types::is_sha256(&authorization.direction_sha256)
        && crate::core::lifecycle::types::is_uuid(&authorization.review_receipt_uid)
        && crate::core::lifecycle::types::is_sha256(&authorization.review_subject_sha256)
        && crate::core::lifecycle::types::is_sha256(&authorization.review_diff_sha256)
        && crate::core::lifecycle::types::is_git_oid(&authorization.reviewed_head_sha)
        && super::super::valid_ids(&authorization.blocking_finding_ids, 128)
        && authorization.prior_review_bindings.iter().all(|binding| {
            crate::core::lifecycle::types::is_uuid(&binding.review_receipt_uid)
                && crate::core::lifecycle::types::is_sha256(&binding.review_subject_sha256)
                && crate::core::lifecycle::types::is_sha256(&binding.review_diff_sha256)
                && crate::core::lifecycle::types::is_git_oid(&binding.reviewed_head_sha)
        })
        && authorization
            .corrective_plan
            .as_ref()
            .is_some_and(|anchor| anchor.well_formed())
}

fn is_revised_direction(
    task: &TaskRecord,
    plan: &CorrectivePlanV1,
    authorization: &ConsolidatedRepairAuthorizationV1,
    prior_direction: &crate::core::planning_work::TaskDecisionRecordV1,
    direction: &crate::core::planning_work::TaskDecisionRecordV1,
) -> bool {
    let Some(failed) = plan.failed_checklist.as_ref() else {
        return false;
    };
    let Some(grant) = task.consolidated_repair.as_ref() else {
        return false;
    };
    direction.validate().is_ok()
        && direction.status == crate::core::planning_work::TaskDecisionStatusV1::Active
        && direction.authority == GateActor::User
        && direction.source
            == crate::core::planning_work::TaskDecisionSourceV1::ExplicitImplementationDirection
        && direction.decision_uid == failed.revised_decision_uid
        && direction.decision_uid == authorization.direction_decision_uid
        && direction.task_uid == task.task_uid
        && direction.task_intent_uid == prior_direction.task_intent_uid
        && direction.task_intent_cycle_uid == prior_direction.task_intent_cycle_uid
        && direction.feature_uid == task.feature_uid
        && direction.task_spec_sha256 == plan.task_spec_sha256
        && direction.approved_plan_sha256 == plan.approved_plan_sha256
        && direction.affected_requirement_ids == prior_direction.affected_requirement_ids
        && direction.affected_requirement_ids == task.approved_requirement_ids
        && direction.source_message_id == authorization.source_message_id
        && direction.source_context_sha256 == authorization.source_context_sha256
        && direction.text == failed.revised_direction_text
        && direction.created_revision == authorization.direction_revision
        && direction.created_at_unix_ms == authorization.direction_created_at_unix_ms
        && direction.created_revision > grant.direction_revision
        && direction.created_at_unix_ms > grant.direction_created_at_unix_ms
        && direction.authorization_receipt.subject_sha256 == authorization.direction_sha256
        && direction.source_message_id != grant.source_message_id
        && task.qa_correction_authorization.as_ref().is_none_or(|qa| {
            direction.decision_uid != qa.operator_decision_uid
                && direction.source_message_id != qa.operator_message_id
        })
        && plan.source_message_id == direction.source_message_id
        && plan.source_context_sha256 == direction.source_context_sha256
        && plan.direction_sha256 == direction.authorization_receipt.subject_sha256
        && super::super::failed_checklist::revised_items_match(failed, &plan.items)
}

fn authorization_matches_rejection(
    task: &TaskRecord,
    plan: &CorrectivePlanV1,
    authorization: &ConsolidatedRepairAuthorizationV1,
) -> bool {
    let Some(failed) = plan.failed_checklist.as_ref() else {
        return false;
    };
    let Some(review) = task.code_review.as_ref() else {
        return false;
    };
    authorization.task_uid == task.task_uid
        && authorization.approved_plan_sha256 == task.approved_plan_sha256
        && authorization.authorized_at_revision == task.revision
        && authorization.direction_created_at_unix_ms > review.recorded_at_unix_ms
        && authorization.review_receipt_uid == review.receipt_uid
        && authorization.review_diff_sha256 == review.subject_sha256
        && authorization.reviewed_head_sha
            == task.reviewed_code_head_sha.clone().unwrap_or_default()
        && authorization.review_subject_sha256
            == task
                .reviewed_code_subject_sha256
                .clone()
                .unwrap_or_default()
        && task.qa_correction_authorization.as_ref().is_none_or(|qa| {
            authorization.review_diff_sha256 != qa.reviewed_diff_sha256
                && authorization.reviewed_head_sha != qa.reviewed_head_sha
                && authorization.review_subject_sha256 != qa.review_subject_sha256
        })
        && authorization.blocking_finding_ids == plan.blocking_finding_ids
        && authorization.prior_review_bindings == plan.prior_review_bindings
        && authorization.direction_decision_uid != failed.prior_decision_uid
        && authorization.review_receipt_uid != failed.prior_plan.rejected_receipt_uid
}

fn corrective_anchor_matches(
    task: &TaskRecord,
    plan: &CorrectivePlanV1,
    authorization: &ConsolidatedRepairAuthorizationV1,
) -> bool {
    let Some(anchor) = authorization.corrective_plan.as_ref() else {
        return false;
    };
    let Some(prior_grant) = task.consolidated_repair.as_ref() else {
        return false;
    };
    let Some(history_hash) = digest(&task.review_history) else {
        return false;
    };
    let Some(grant_hash) = digest(prior_grant) else {
        return false;
    };
    let Some(items_hash) =
        super::super::plan_items_sha256(&plan.items, plan.failed_checklist.as_deref())
    else {
        return false;
    };
    anchor.well_formed()
        && anchor.task_spec_sha256 == plan.task_spec_sha256
        && anchor.prior_grant_decision_uid == prior_grant.direction_decision_uid
        && anchor.prior_grant_sha256 == grant_hash
        && anchor.review_history_sha256 == history_hash
        && anchor.review_history_revision == task.revision
        && anchor.plan_items_sha256 == items_hash
}
