use serde::{Deserialize, Serialize};

use super::super::types::GateReceipt;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskEvent {
    Start,
    ImplementationFinished {
        code_sha256: String,
    },
    /// Invalidate completion gates when application-controlled destination
    /// integration changes the exact parent head before PR publication.
    PublicationHeadChanged {
        code_sha256: String,
        head_sha: String,
    },
    CodeReview {
        receipt: GateReceipt,
        reviewed_head_sha: String,
        review_subject_sha256: String,
    },
    /// Re-review an unchanged implementation after fresh bound verification
    /// evidence resolves a prior no-finding ReviewUnable result.
    ReviewEvidenceRetry {
        receipt: GateReceipt,
        reviewed_head_sha: String,
        review_subject_sha256: String,
        prior_receipt_sha256: String,
        prior_lifecycle_receipt_uid: String,
        prior_review_subject_sha256: String,
        prior_reviewer_run_id: String,
        prior_reviewer_session_id: String,
        prior_outcome: crate::harness::prompt_catalog::ReviewOutcomeV1,
        prior_findings_count: u16,
        verification_sha256: String,
    },
    BeginRepair,
    /// Explicit user authorization for one additional same-subject batch after
    /// the ordinary repair budget. The bound direction is persisted separately.
    ConsolidatedRepairAuthorized {
        authorization: super::super::ConsolidatedRepairAuthorizationV1,
    },
    /// Explicit operator adoption of the sole recovery plan after the bounded
    /// ordinary and post-QA repair budget is exhausted.
    CorrectivePlanAdopted {
        authorization: Box<super::super::ConsolidatedRepairAuthorizationV1>,
        plan: Box<super::super::CorrectivePlanV1>,
    },
    /// Proposes one checklist-specific recovery after the adopted plan's
    /// changed-head implementation receives a fresh independent rejection.
    /// This event is not accepted by generic task transitions; a dedicated
    /// atomic store transaction must validate and persist it.
    FailedChecklistRemediationProposed {
        plan: Box<super::super::CorrectivePlanV1>,
    },
    ConsolidatedRepairDispatchClaimed {
        review_subject_sha256: String,
        reviewed_head_sha: String,
        blocking_finding_ids: Vec<String>,
    },
    /// Manager consumes the one authorization only after current batch checks.
    BeginConsolidatedRepair,
    RuntimeQaRequested(crate::runtime_qa::QaRunRequestV1),
    /// Explicitly consume the one correction authorization for the exact
    /// blocked production desktop report and approved implementation review.
    AuthorizeQaCorrection {
        authorization: super::QaCorrectionAuthorizationV1,
    },
    RuntimeQaScenarioRevisionRequested {
        request: Box<crate::runtime_qa::QaRunRequestV1>,
        previous_proposal_sha256: String,
        feedback: String,
    },
    RuntimeQaScenarioObservationsProvided {
        request_id: String,
        observations: String,
    },
    RuntimeQaWorkerStarted {
        request_id: String,
    },
    RuntimeQaBlocked {
        request_id: String,
        reason: String,
        result_sha256: Option<String>,
        evidence_manifest_sha256: Option<String>,
    },
    /// Persist an actionable blocker when no safe request can be constructed.
    RuntimeQaUnavailable {
        reason: String,
    },
    RuntimeQaCompleted {
        request_id: String,
        receipt: GateReceipt,
        result_sha256: String,
        evidence_manifest_sha256: String,
        reviewer_execution_id: String,
        reviewer_session_id: String,
    },
    /// Record a headless/otherwise non-visual target decision after a reviewer
    /// assessment and explicit Manager approval; this is not a QA pass.
    RuntimeQaNotApplicable {
        assessment: Box<crate::runtime_qa::QaApplicabilityAssessmentV1>,
        reviewer_receipt: Box<GateReceipt>,
        receipt: Box<GateReceipt>,
    },
    ReconcileSpec {
        receipt: GateReceipt,
        pr_work_item_uid: String,
    },
    /// Complete a refreshed parent after destination integration; retain its
    /// existing PR preparation work item instead of creating a duplicate.
    PublicationGatesRefreshed {
        receipt: GateReceipt,
    },
    SpecReconciliationBlocked {
        reason: String,
        proposal_sha256: String,
        spec_sha256: String,
        proposal_json: Option<String>,
    },
    SpecReconciliationRetry {
        current_spec_sha256: String,
    },
    /// Clear only a persisted size-only preflight blocker after the caller has
    /// rebuilt and validated the exact current reconciliation request.
    SpecReconciliationSizePreflightRetry {
        current_spec_sha256: String,
        blocker_sha256: String,
    },
    /// A user requested one normal rerun for this exact saved proposal.
    SpecReconciliationCorrectionRequested {
        current_spec_sha256: String,
        proposal_sha256: String,
    },
    /// Complete an owned subtask after its own review, QA, and spec checks.
    /// Subtasks are included in the parent task's eventual PR.
    SubtaskReconciled {
        receipt: GateReceipt,
    },
    Cancel,
}
