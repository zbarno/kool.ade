use serde::{Deserialize, Serialize};

use super::types::{GateReceipt, TaskPhase};

mod consolidated_repair;
mod corrective_plan;
mod events;
mod qa;
mod qa_correction;
mod transitions;
pub(in crate::core::lifecycle) use corrective_plan::FailedChecklistAdoptionEvidence;
pub use corrective_plan::{
    CorrectivePlanAnchorV1, CorrectivePlanItemV1, CorrectivePlanV1,
    FailedChecklistFindingBindingV1, FailedChecklistRemediationV1, plan_items_sha256,
};
pub(crate) use corrective_plan::{PriorGrantDecisionScope, prior_grant_decision_matches};
pub use events::TaskEvent;
pub use qa::{BoundScenarioObservationsV1, QaExecutionStateV1, QaExecutionStatusV1};
pub use qa_correction::QaCorrectionAuthorizationV1;

const MAX_REVIEW_ATTEMPTS: usize = 8;
const MAX_REPAIR_ATTEMPTS: u8 = 3;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TaskRecord {
    pub schema_version: u16,
    pub task_uid: String,
    pub feature_uid: String,
    /// UID of the persisted planning item this lifecycle identity tracks.
    #[serde(default)]
    pub planning_item_uid: Option<String>,
    /// Hash of the task content, domain-bound to `approved_plan_sha256`.
    #[serde(default)]
    pub task_spec_sha256: Option<String>,
    /// Subtasks belong to exactly one standalone task and do not create their
    /// own pull request. `None` identifies a standalone task.
    #[serde(default)]
    pub parent_task_uid: Option<String>,
    /// Stable direct children owned by this standalone task.
    #[serde(default)]
    pub subtask_uids: Vec<String>,
    /// Approved implementation dependencies within the same task batch.
    #[serde(default)]
    pub dependency_task_uids: Vec<String>,
    /// Stable requirements assigned by the approved task decomposition.
    pub approved_requirement_ids: Vec<String>,
    pub phase: TaskPhase,
    pub revision: u64,
    pub approved_plan_sha256: String,
    /// Diff hash reviewed by CodeReviewer. Kept separate from the Git commit OID.
    pub implementation_sha256: Option<String>,
    /// Exact verified task-clone commit included in the CodeReviewer subject.
    #[serde(default)]
    pub reviewed_code_head_sha: Option<String>,
    /// Hash of the complete immutable CodeReviewer subject, including the head.
    #[serde(default)]
    pub reviewed_code_subject_sha256: Option<String>,
    pub code_review: Option<GateReceipt>,
    /// Append-only outcomes for independent reviews across repair cycles.
    #[serde(default)]
    pub review_history: Vec<GateReceipt>,
    #[serde(default)]
    pub repair_attempts: u8,
    /// One explicitly approved consolidated review repair, scoped to the latest
    /// blocking review and consumed by the normal Manager batch dispatcher.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub consolidated_repair: Option<ConsolidatedRepairAuthorizationV1>,
    /// One explicit terminal recovery plan, adopted after the ordinary ceiling.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub corrective_plan: Option<CorrectivePlanV1>,
    /// One operator-authorized implementation correction for an exact blocked
    /// production desktop QA report. Its original bindings remain immutable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qa_correction_authorization: Option<QaCorrectionAuthorizationV1>,
    pub runtime_qa: Option<GateReceipt>,
    #[serde(default)]
    pub qa_execution: Option<QaExecutionStateV1>,
    pub spec_reconciliation: Option<GateReceipt>,
    #[serde(default)]
    pub spec_reconciliation_blocker: Option<String>,
    #[serde(default)]
    pub spec_reconciliation_proposal_sha256: Option<String>,
    #[serde(default)]
    pub spec_reconciliation_spec_sha256: Option<String>,
    /// Canonical validated SpecDelta proposal awaiting explicit user resolution.
    #[serde(default)]
    pub spec_reconciliation_proposal_json: Option<String>,
    pub pr_work_item_uid: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConsolidatedRepairAuthorizationV1 {
    pub task_uid: String,
    pub approved_plan_sha256: String,
    pub source_message_id: String,
    pub source_context_sha256: String,
    pub direction_decision_uid: String,
    pub direction_revision: u64,
    pub direction_created_at_unix_ms: u64,
    pub direction_sha256: String,
    pub review_receipt_uid: String,
    pub review_subject_sha256: String,
    pub review_diff_sha256: String,
    pub reviewed_head_sha: String,
    pub blocking_finding_ids: Vec<String>,
    pub authorized_at_revision: u64,
    pub consumed: bool,
    /// Earlier authorized review subjects remain available for replay checks.
    #[serde(default)]
    pub prior_review_bindings: Vec<ConsolidatedRepairReviewBindingV1>,
    /// Present only when this grant was created by the distinct terminal
    /// corrective-plan adoption event.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub corrective_plan: Option<Box<CorrectivePlanAnchorV1>>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConsolidatedRepairReviewBindingV1 {
    pub review_receipt_uid: String,
    pub review_subject_sha256: String,
    pub review_diff_sha256: String,
    pub reviewed_head_sha: String,
}

impl TaskRecord {
    pub fn repair_budget_exhausted(&self) -> bool {
        self.repair_attempts >= MAX_REPAIR_ATTEMPTS
    }

    pub fn can_accept_repair_review(&self) -> bool {
        self.phase == TaskPhase::Repairing
            && self.review_history.len() < self.max_review_history()
            && (!self.repair_budget_exhausted() || self.can_begin_consolidated_repair())
    }
}

mod validation;
