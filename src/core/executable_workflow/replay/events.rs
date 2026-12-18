//! Durable workflow observations shared by the journal and its read-only projections.
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ReviewedPlan {
    pub snapshot: Uuid,
    pub sha256: String,
    pub user_confirmation: Uuid,
    pub independent_review: Uuid,
}

impl ReviewedPlan {
    pub(crate) fn matches_observation(
        &self,
        attempt: &crate::core::lifecycle::plan_snapshot::PlanReviewObservation,
    ) -> bool {
        use crate::harness::prompt_catalog::ReviewOutcomeV1;
        // Older observations can lack verdict detail. Their native approval
        // still has to identify the same receipt and exact plan snapshot.
        attempt.receipt == self.independent_review
            && attempt.snapshot == self.snapshot
            && attempt.snapshot_sha256 == self.sha256
            && matches!(attempt.outcome, None | Some(ReviewOutcomeV1::Pass))
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case", tag = "type", deny_unknown_fields)]
pub enum Transition {
    Activated,
    Paused,
    Resumed,
    Superseded {
        replacement_version: std::num::NonZeroU32,
        replacement_execution: Uuid,
        migration_digest: String,
    },
    Cancelled {
        generation: u64,
    },
    Started {
        node: String,
    },
    PlanReviewRequested {
        node: String,
        subject: String,
    },
    PlanReviewObserved {
        node: String,
        subject: String,
        attempt: crate::core::lifecycle::plan_snapshot::PlanReviewObservation,
    },
    PlanRemediationObserved {
        node: String,
        subject: String,
        receipt: Uuid,
        disposition_sha256: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        result: Option<Box<crate::core::lifecycle::PlanRepairResult>>,
    },
    PlanReviewed {
        node: String,
        subject: String,
        evidence: ReviewedPlan,
    },
    ApprovalRequested {
        node: String,
        subject: String,
    },
    ApprovalRecorded {
        node: String,
        subject: String,
        receipt: Uuid,
    },
    PlanApprovalRecorded {
        node: String,
        subject: String,
        receipt: Box<crate::core::lifecycle::GateReceipt>,
    },
    PullRequestOpened {
        node: String,
        receipt: String,
        preview: String,
        result: String,
    },
    HostedChecksObserved {
        node: String,
        publication: String,
        digest: String,
    },
    PublicationAuthorized {
        node: String,
        preview: String,
        scope: String,
        receipt: Box<crate::core::lifecycle::GateReceipt>,
    },
    PublicationPrepared {
        node: String,
        subject: String,
        reconciliation: String,
    },
    SpecificationReconciled {
        node: String,
        qa: String,
        digest: String,
        sequence: u64,
        synchronized: bool,
    },
    RuntimeQaRetryPrepared {
        node: String,
        prior_report: String,
        request: String,
    },
    RuntimeQaReported {
        node: String,
        request: String,
        digest: String,
        outcome: crate::runtime_qa::QaOutcome,
    },
    RuntimeArtifactsVerified {
        request: String,
        node: String,
        assignment: String,
        digest: String,
    },
    RuntimeQaAssigned {
        node: String,
        review: String,
        digest: String,
    },
    IntegrationReviewed {
        node: String,
        subject: String,
        digest: String,
        approved: bool,
    },
    ValidationRepairApplied {
        node: String,
        failed: String,
        candidate: String,
        next_attempt: usize,
    },
    ValidationOutcomeUnknown {
        node: String,
        subject: String,
        digest: String,
    },
    ValidationChecked {
        node: String,
        subject: String,
        digest: String,
        passed: bool,
    },
    GroupIntegrated {
        node: String,
        batch: String,
        digest: String,
    },
    ChildStarted {
        node: String,
        task: Uuid,
        attempt: Uuid,
    },
    ChildFinished {
        node: String,
        task: Uuid,
        attempt: Uuid,
        verified_head: Option<String>,
    },
    ChildRemoteRecoveryObserved {
        node: String,
        task: Uuid,
        attempt: Uuid,
        remote_execution: Uuid,
        state: Option<crate::execution::contract::ExecutionLifecycleV1>,
    },
    ChildRemoteRecoveryResolved {
        node: String,
        task: Uuid,
        attempt: Uuid,
        remote_execution: Uuid,
        state: crate::execution::contract::ExecutionLifecycleV1,
        proof_digest: String,
    },
    TaskGroupExpanded {
        node: String,
        digest: String,
    },
    TaskGraphProduced {
        node: String,
        digest: String,
    },
    WorkspacePrepared {
        node: String,
        digest: String,
    },
    ArtifactProduced {
        node: String,
        output: String,
        digest: String,
    },
    Succeeded {
        node: String,
    },
    Traversed {
        edge: String,
    },
    Completed,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ObservedEvent {
    pub schema_version: u32,
    pub execution: Uuid,
    pub graph_digest: String,
    pub sequence: u64,
    pub observed_at: chrono::DateTime<chrono::Utc>,
    pub transition: Transition,
}
