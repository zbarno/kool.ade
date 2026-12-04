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

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case", tag = "type", deny_unknown_fields)]
pub enum Transition {
    Activated,
    Paused,
    Resumed,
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
