use serde::{Deserialize, Serialize};

use crate::core::lifecycle::types::{is_git_oid, is_sha256, is_uuid};
use crate::core::lifecycle::{GateActor, GateDecision, QaExecutionStatusV1, TaskPhase, TaskRecord};

/// Immutable lifecycle binding for the single operator-authorized correction
/// following an exact production Linux Desktop Incomplete report.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct QaCorrectionAuthorizationV1 {
    pub task_uid: String,
    pub approved_plan_sha256: String,
    pub qa_run_id: String,
    pub report_sha256: String,
    pub evidence_manifest_sha256: String,
    pub review_receipt_uid: String,
    pub review_subject_sha256: String,
    pub reviewed_head_sha: String,
    pub reviewed_diff_sha256: String,
    pub operator_decision_uid: String,
    pub operator_message_id: String,
    pub operator_created_at_unix_ms: u64,
    pub operator_source_context_sha256: String,
    pub direction_sha256: String,
    pub authorized_at_revision: u64,
}

impl QaCorrectionAuthorizationV1 {
    pub(super) fn well_formed(&self) -> bool {
        is_uuid(&self.task_uid)
            && is_sha256(&self.approved_plan_sha256)
            && is_uuid(&self.qa_run_id)
            && is_sha256(&self.report_sha256)
            && is_sha256(&self.evidence_manifest_sha256)
            && is_uuid(&self.review_receipt_uid)
            && is_sha256(&self.review_subject_sha256)
            && is_git_oid(&self.reviewed_head_sha)
            && is_sha256(&self.reviewed_diff_sha256)
            && is_uuid(&self.operator_decision_uid)
            && !self.operator_message_id.trim().is_empty()
            && self.operator_message_id.len() <= 128
            && !self.operator_message_id.contains('\0')
            && self.operator_created_at_unix_ms > 0
            && is_sha256(&self.operator_source_context_sha256)
            && is_sha256(&self.direction_sha256)
    }
}

impl TaskRecord {
    pub fn can_authorize_qa_correction(&self, authorization: &QaCorrectionAuthorizationV1) -> bool {
        self.valid_qa_correction_authorization(authorization)
    }

    pub fn has_current_qa_correction_review(&self) -> bool {
        let Some(authorization) = self.qa_correction_authorization.as_ref() else {
            return false;
        };
        self.review_history.last().is_some_and(|receipt| {
            receipt.receipt_uid == authorization.review_receipt_uid
                && receipt.subject_uid == self.task_uid
                && receipt.subject_sha256 == authorization.reviewed_diff_sha256
                && receipt.decision == GateDecision::Approved
                && receipt.actor == GateActor::IndependentReviewer
        })
    }

    pub(super) fn valid_qa_correction_authorization(
        &self,
        authorization: &QaCorrectionAuthorizationV1,
    ) -> bool {
        let Some(qa) = self.qa_execution.as_ref() else {
            return false;
        };
        let Some(request) = qa.request.as_ref() else {
            return false;
        };
        let Some(review) = self.code_review.as_ref() else {
            return false;
        };
        self.phase == TaskPhase::AwaitingRuntimeQa
            && self.review_history.len() >= super::MAX_REVIEW_ATTEMPTS
            && self.qa_correction_authorization.is_none()
            && authorization.well_formed()
            && authorization.task_uid == self.task_uid
            && authorization.approved_plan_sha256 == self.approved_plan_sha256
            && authorization.authorized_at_revision == self.revision
            && request.validate().is_ok()
            && request.mode == crate::runtime_qa::QaRunMode::Production
            && request.relevant_platforms == [crate::runtime_qa::QaPlatform::LinuxDesktop]
            && request.workflow_subject.is_none()
            && request.qa_run_id == authorization.qa_run_id
            && request.parent_task_uid == self.task_uid
            && request.approved_spec_hash == self.approved_plan_sha256
            && qa.status == QaExecutionStatusV1::Blocked
            && qa.has_blocked_incomplete_report()
            && qa.result_sha256.as_deref() == Some(authorization.report_sha256.as_str())
            && qa.evidence_manifest_sha256.as_deref()
                == Some(authorization.evidence_manifest_sha256.as_str())
            && review.receipt_uid == authorization.review_receipt_uid
            && review.actor == GateActor::IndependentReviewer
            && review.decision == GateDecision::Approved
            && review.subject_uid == self.task_uid
            && authorization.operator_created_at_unix_ms > review.recorded_at_unix_ms
            && review.subject_sha256 == authorization.reviewed_diff_sha256
            && self.implementation_sha256.as_deref()
                == Some(authorization.reviewed_diff_sha256.as_str())
            && self.reviewed_code_head_sha.as_deref()
                == Some(authorization.reviewed_head_sha.as_str())
            && self.reviewed_code_subject_sha256.as_deref()
                == Some(authorization.review_subject_sha256.as_str())
            && request.code_head_sha == authorization.reviewed_head_sha
            && request.complete_diff_hash == authorization.reviewed_diff_sha256
            && request.review_subject_sha256 == authorization.review_subject_sha256
            && self.consolidated_repair.as_ref().is_none_or(|prior| {
                !prior.consumed
                    || (authorization.operator_decision_uid != prior.direction_decision_uid
                        && authorization.operator_message_id != prior.source_message_id)
            })
            && self.review_history.iter().any(|receipt| {
                receipt.receipt_uid == authorization.review_receipt_uid
                    && receipt.decision == GateDecision::Approved
                    && receipt.subject_sha256 == authorization.reviewed_diff_sha256
            })
    }
}
