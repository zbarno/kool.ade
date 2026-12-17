use serde::{Deserialize, Serialize};

use crate::runtime_qa::QaRunRequestV1;

use crate::core::lifecycle::{GateActor, GateDecision, GateReceipt, types::is_sha256};

mod applicability;
mod validation;
pub(super) use applicability::valid_not_applicable;

pub(super) struct QaCompletion {
    pub qa_run_id: String,
    pub result_sha256: String,
    pub evidence_manifest_sha256: String,
    pub reviewer_execution_id: String,
    pub reviewer_session_id: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum QaExecutionStatusV1 {
    Pending,
    Running,
    Blocked,
    Completed,
    NotApplicable,
}

/// Durable pointer to one independently executed QA attempt.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct QaExecutionStateV1 {
    pub schema_version: u16,
    pub status: QaExecutionStatusV1,
    pub request: Option<QaRunRequestV1>,
    #[serde(default)]
    pub request_task_revision: Option<u64>,
    #[serde(default)]
    pub dispatch_task_revision: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scenario_feedback: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scenario_observations: Option<BoundScenarioObservationsV1>,
    pub blocked_reason: Option<String>,
    pub result_sha256: Option<String>,
    pub evidence_manifest_sha256: Option<String>,
    pub reviewer_execution_id: Option<String>,
    pub reviewer_session_id: Option<String>,
    #[serde(default)]
    pub applicability: Option<crate::runtime_qa::QaApplicabilityAssessmentV1>,
}

impl QaExecutionStateV1 {
    pub(crate) fn has_blocked_infrastructure_report(&self) -> bool {
        self.status == QaExecutionStatusV1::Blocked
            && self.blocked_reason.as_deref() == Some("runtime QA outcome: InfrastructureBlocked")
            && self.dispatch_task_revision.is_some()
            && self.result_sha256.is_some()
            && self.evidence_manifest_sha256.is_some()
    }

    pub(crate) fn has_blocked_incomplete_report(&self) -> bool {
        self.status == QaExecutionStatusV1::Blocked
            && self.blocked_reason.as_deref() == Some("runtime QA outcome: Incomplete")
            && self.dispatch_task_revision.is_some()
            && self.result_sha256.is_some()
            && self.evidence_manifest_sha256.is_some()
    }

    pub(crate) fn has_dispatched_block_without_report(&self) -> bool {
        self.status == QaExecutionStatusV1::Blocked
            && self.blocked_reason.as_deref()
                == Some("QA assertion cannot pass without observed evidence")
            && self.dispatch_task_revision.is_some()
            && self.result_sha256.is_none()
            && self.evidence_manifest_sha256.is_none()
    }

    pub(super) fn pending() -> Self {
        Self {
            schema_version: 1,
            status: QaExecutionStatusV1::Pending,
            request: None,
            request_task_revision: None,
            dispatch_task_revision: None,
            scenario_feedback: None,
            scenario_observations: None,
            blocked_reason: None,
            result_sha256: None,
            evidence_manifest_sha256: None,
            reviewer_execution_id: None,
            reviewer_session_id: None,
            applicability: None,
        }
    }

    pub(super) fn record_block(
        &mut self,
        request_id: &str,
        reason: String,
        result_sha256: Option<String>,
        evidence_manifest_sha256: Option<String>,
    ) -> Result<(), String> {
        if !matches!(
            self.status,
            QaExecutionStatusV1::Pending | QaExecutionStatusV1::Running
        ) || self
            .request
            .as_ref()
            .map(|request| request.qa_run_id.as_str())
            != Some(request_id)
            || reason.trim().is_empty()
            || reason.len() > 2048
            || result_sha256.as_ref().is_some_and(|hash| !is_sha256(hash))
            || evidence_manifest_sha256
                .as_ref()
                .is_some_and(|hash| !is_sha256(hash))
            || result_sha256.is_some() != evidence_manifest_sha256.is_some()
        {
            return Err("runtime QA block does not match the pending request".into());
        }
        self.status = QaExecutionStatusV1::Blocked;
        self.scenario_observations = None;
        self.applicability = None;
        self.blocked_reason = Some(reason);
        self.result_sha256 = result_sha256;
        self.evidence_manifest_sha256 = evidence_manifest_sha256;
        Ok(())
    }

    pub(super) fn record_worker_started(
        &mut self,
        request_id: &str,
        task_revision: u64,
    ) -> Result<(), String> {
        if self.status != QaExecutionStatusV1::Pending
            || self
                .request
                .as_ref()
                .map(|request| request.qa_run_id.as_str())
                != Some(request_id)
        {
            return Err("runtime QA dispatch claim does not match the pending request".into());
        }
        self.status = QaExecutionStatusV1::Running;
        self.dispatch_task_revision = Some(task_revision);
        self.scenario_observations = None;
        Ok(())
    }

    pub(super) fn record_unavailable(&mut self, reason: String) -> Result<(), String> {
        let pre_request_without_evidence = self.request.is_none()
            && self.request_task_revision.is_none()
            && self.scenario_feedback.is_none()
            && self.dispatch_task_revision.is_none()
            && self.result_sha256.is_none()
            && self.evidence_manifest_sha256.is_none()
            && self.reviewer_execution_id.is_none()
            && self.reviewer_session_id.is_none()
            && self.applicability.is_none();
        if !matches!(
            self.status,
            QaExecutionStatusV1::Pending | QaExecutionStatusV1::Blocked
        ) || !pre_request_without_evidence
            || reason.trim().is_empty()
            || reason.len() > 2048
        {
            return Err("runtime QA unavailability is not a pending request blocker".into());
        }
        self.status = QaExecutionStatusV1::Blocked;
        self.scenario_observations = None;
        self.applicability = None;
        self.blocked_reason = Some(reason);
        Ok(())
    }

    pub(super) fn record_completion(
        &mut self,
        task_uid: &str,
        completion: QaCompletion,
        receipt: &GateReceipt,
    ) -> Result<(), String> {
        let QaCompletion {
            qa_run_id,
            result_sha256,
            evidence_manifest_sha256,
            reviewer_execution_id,
            reviewer_session_id,
        } = completion;
        let request = self
            .request
            .as_ref()
            .ok_or("runtime QA request is missing")?;
        if !matches!(
            self.status,
            QaExecutionStatusV1::Pending | QaExecutionStatusV1::Running
        ) || request.qa_run_id != qa_run_id
            || !is_sha256(&result_sha256)
            || !is_sha256(&evidence_manifest_sha256)
            || !is_uuid(&reviewer_execution_id)
            || !is_uuid(&reviewer_session_id)
            || request.author_run_id == reviewer_execution_id
            || request.author_session_id == reviewer_session_id
            || receipt.actor != GateActor::IndependentReviewer
            || !matches!(
                receipt.decision,
                GateDecision::Approved | GateDecision::Rejected | GateDecision::ChangesRequested
            )
            || receipt.subject_uid != task_uid
            || receipt.subject_sha256 != request.complete_diff_hash
            || receipt.author_run_id.as_deref() != Some(request.author_run_id.as_str())
            || receipt.author_session_id.as_deref() != Some(request.author_session_id.as_str())
            || receipt.reviewer_run_id.as_deref() != Some(&reviewer_execution_id)
            || receipt.reviewer_session_id.as_deref() != Some(&reviewer_session_id)
            || !receipt
                .evidence_refs
                .iter()
                .any(|item| item == &format!("runtime-qa:{qa_run_id}/result"))
            || !receipt.evidence_refs.iter().any(|item| {
                item == &format!("runtime-qa:{qa_run_id}/evidence:{evidence_manifest_sha256}")
            })
        {
            return Err(
                "runtime QA completion is not bound to its exact independent report".into(),
            );
        }
        self.status = QaExecutionStatusV1::Completed;
        self.scenario_observations = None;
        self.applicability = None;
        self.blocked_reason = None;
        self.result_sha256 = Some(result_sha256);
        self.evidence_manifest_sha256 = Some(evidence_manifest_sha256);
        self.reviewer_execution_id = Some(reviewer_execution_id);
        self.reviewer_session_id = Some(reviewer_session_id);
        Ok(())
    }

    pub(super) fn record_not_applicable(
        &mut self,
        assessment: crate::runtime_qa::QaApplicabilityAssessmentV1,
    ) -> Result<(), String> {
        let eligible = self.status == QaExecutionStatusV1::Pending
            || (self.status == QaExecutionStatusV1::Blocked && self.request.is_none());
        if !eligible
            || self.request.is_some()
            || assessment.validate().is_err()
            || assessment.applicability != crate::runtime_qa::QaApplicability::NotApplicable
        {
            return Err("runtime QA applicability decision is not pending or valid".into());
        }
        self.status = QaExecutionStatusV1::NotApplicable;
        self.scenario_observations = None;
        self.blocked_reason = None;
        self.result_sha256 = None;
        self.evidence_manifest_sha256 = None;
        self.reviewer_execution_id = None;
        self.reviewer_session_id = None;
        self.applicability = Some(assessment);
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BoundScenarioObservationsV1 {
    pub task_revision: u64,
    pub request_id: String,
    pub text: String,
}

pub(super) fn is_uuid(value: &str) -> bool {
    uuid::Uuid::parse_str(value).is_ok_and(|id| id.hyphenated().to_string() == value)
}

#[cfg(test)]
mod tests {
    use super::{QaExecutionStateV1, QaExecutionStatusV1};

    #[test]
    fn pre_request_unavailability_can_be_refreshed_without_qa_evidence() {
        let mut state = QaExecutionStateV1::pending();
        state
            .record_unavailable("old prerequisite reason".into())
            .unwrap();
        state
            .record_unavailable("new prerequisite reason".into())
            .unwrap();

        assert_eq!(state.status, QaExecutionStatusV1::Blocked);
        assert_eq!(
            state.blocked_reason.as_deref(),
            Some("new prerequisite reason")
        );
        assert!(state.request.is_none());
        assert!(state.request_task_revision.is_none());
        assert!(state.scenario_feedback.is_none());
        assert!(state.dispatch_task_revision.is_none());
        assert!(state.result_sha256.is_none());
        assert!(state.evidence_manifest_sha256.is_none());
    }

    #[test]
    fn pre_request_unavailability_cannot_replace_dispatched_or_evidenced_state() {
        let mut dispatched = QaExecutionStateV1::pending();
        dispatched.status = QaExecutionStatusV1::Blocked;
        dispatched.blocked_reason = Some("old reason".into());
        dispatched.dispatch_task_revision = Some(4);
        assert!(dispatched.record_unavailable("new reason".into()).is_err());

        let mut requested = QaExecutionStateV1::pending();
        requested.status = QaExecutionStatusV1::Blocked;
        requested.blocked_reason = Some("old reason".into());
        requested.request_task_revision = Some(3);
        assert!(requested.record_unavailable("new reason".into()).is_err());

        let mut revised = QaExecutionStateV1::pending();
        revised.status = QaExecutionStatusV1::Blocked;
        revised.blocked_reason = Some("old reason".into());
        revised.scenario_feedback = Some("revise this scenario".into());
        assert!(revised.record_unavailable("new reason".into()).is_err());

        let mut evidenced = QaExecutionStateV1::pending();
        evidenced.status = QaExecutionStatusV1::Blocked;
        evidenced.blocked_reason = Some("old reason".into());
        evidenced.result_sha256 = Some("a".repeat(64));
        evidenced.evidence_manifest_sha256 = Some("b".repeat(64));
        assert!(evidenced.record_unavailable("new reason".into()).is_err());
    }
}
