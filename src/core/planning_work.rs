//! Versioned durable work records for planning requests that may not yet have
//! produced a feature specification.
use serde::{Deserialize, Serialize};

mod code_review_disposition;
mod cycles;
mod decisions;
mod history;
mod intent;
mod liveness;
mod projection;
mod storage;
mod validation;
pub use code_review_disposition::{
    CodeReviewDispositionStatusV1, CodeReviewFindingDispositionV1,
    MAX_CODE_REVIEW_ARBITRATION_ATTEMPTS,
};
pub use cycles::{MAX_TASK_INTENT_CYCLE_GOAL_BYTES, TaskIntentCycleV1, start_follow_up_cycle};
pub use decisions::{
    MAX_TASK_DECISION_BYTES, TaskDecisionAuthorityReceiptV1, TaskDecisionRecordV1,
    TaskDecisionSourceV1, TaskDecisionStatusV1, ValidatedTaskDirections, save_task_decision,
    task_decision_bundle, task_decision_context,
};
pub use history::{
    TaskIntentEventEvidenceV1, TaskIntentEventKindV1, TaskIntentEventV1, TaskIntentGateKindV1,
    capture_authoritative_events,
};
pub(super) use intent::normalize_task_intents;
pub use liveness::liveness_recovery_task;
use validation::validate;
pub use validation::{routing_for_feature, save, save_expected};
mod answered;
pub mod operational_recovery;
mod plan_confirmation;
mod reconcile;
pub use answered::reconcile_answered_child;
pub use plan_confirmation::{
    OwnershipResolution, PLAN_CONFIRMATION_SCHEMA, PlanConfirmationAnnouncement,
    PlanConfirmationReport, PlanConfirmationV1, PlanNotReadyCause, ReadinessEvaluationRequest,
    reconcile as reconcile_plan_confirmation, reconcile_with_prompt_claim, resolve_competing_root,
};
#[cfg(test)]
mod tests;

pub(crate) use projection::prompt_context;
pub use projection::{cards, context, find_card};
#[cfg(target_os = "linux")]
pub(crate) use reconcile::DECOMPOSITION_DETAIL;
pub use reconcile::{completed_turn_status, reconcile_inactive, reconcile_inactive_excluding};
pub use storage::{
    append_discovered, find, load, load_expected, record_changes,
    recover_unmapped_primary_git_intents,
};
pub(crate) use storage::{linked_executable_task_changes, load_one};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkKind {
    #[default]
    Feature,
    ProjectPlanning,
    Bug,
    NewProject,
    DocumentationRefresh,
    Question,
    TaskGeneration,
    PlanReviewDisposition,
    PlanConfirmation,
    CodeReviewDisposition,
    QaFindingDisposition,
}

impl WorkKind {
    /// New Task request types that create a durable TaskIntent root.
    pub fn starts_task_intent(self) -> bool {
        matches!(
            self,
            Self::Feature
                | Self::Bug
                | Self::NewProject
                | Self::DocumentationRefresh
                | Self::Question
        )
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Feature => "Feature",
            Self::ProjectPlanning => "Project planning",
            Self::Bug => "Bug",
            Self::NewProject => "New Project",
            Self::DocumentationRefresh => "Refresh Documentation",
            Self::Question => "Question",
            Self::TaskGeneration => "Task generation",
            Self::PlanReviewDisposition => "Plan review",
            Self::PlanConfirmation => "Review and approve plan",
            Self::CodeReviewDisposition => "Code review",
            Self::QaFindingDisposition => "Runtime QA finding",
        }
    }

    pub fn harness_route_category(self) -> &'static str {
        use crate::persistence::harness_settings as routes;
        match self {
            Self::Feature => routes::FEATURE_PLANNING,
            Self::ProjectPlanning => routes::FEATURE_PLANNING,
            Self::Bug | Self::Question => routes::INVESTIGATION,
            Self::NewProject => routes::SPECIFICATION,
            Self::DocumentationRefresh => routes::DOCUMENTATION,
            Self::TaskGeneration => routes::TASK_GENERATION,
            Self::PlanReviewDisposition
            | Self::PlanConfirmation
            | Self::CodeReviewDisposition
            | Self::QaFindingDisposition => routes::MANAGER,
        }
    }

    pub fn planning_guidance(self) -> &'static str {
        match self {
            Self::Feature => {
                "Plan the requested new behavior and create a concise feature specification. Ground it in relevant existing documents and avoid boilerplate or repeating details in multiple sections."
            }
            Self::ProjectPlanning => {
                "Continue the shared project specification conversation. Preserve its global identity and context; create a TaskIntent only when the user explicitly starts a typed New Task."
            }
            Self::Bug => {
                "Inspect current behavior and repository evidence in bug-triage mode: first reproduce the reported failure or trace the relevant execution path, then identify and record the most likely root cause with exact repository evidence before planning a fix. Separate observed facts from hypotheses, and state what evidence would confirm or rule out each hypothesis. Inspect only the relevant repository slice and continue in bounded chunks; do not attempt a whole-repository survey. Once the cause is supported, write a concise corrective specification with the smallest fix, affected behavior, regression checks, and any risks. Do not plan a speculative fix while the cause is unknown. Do not ask about already established intended behavior unless expected behavior is genuinely unclear; ask only for missing reproduction details or evidence the user uniquely has. If evidence cannot be obtained safely, record the precise blocker and next diagnostic step rather than guessing. Avoid duplicating the report or repeating a requirement across sections."
            }
            Self::NewProject => {
                "Establish the product problem, users, outcome, scope, constraints, major behaviors, architecture, risks, and unknowns progressively. Record only agreed or evidenced details; do not fill unknown sections with generic boilerplate or repeat the same fact."
            }
            Self::DocumentationRefresh => {
                "Analyze the existing repository to build or refresh its project documentation. Start from existing repo-level documentation and inspect source code to verify and fill gaps. If Kool.ad/e project artifacts are missing or incomplete, create useful evidence-based product documents instead of assuming an existing specification is complete. Record contradictions, missing decisions, and unresolved questions as Needs Attention tasks. Record suspected bugs, vulnerabilities, and other quality risks as Todo triage tasks with evidence and uncertainty clearly stated. Do not fix findings or propose implementation as if confirmed. Preserve established facts, avoid boilerplate, and continue in bounded coherent slices until the codebase has been adequately documented."
            }
            Self::Question => {
                "Investigate and answer directly with repository evidence. Do not create a specification unless the answer uncovers a separate user decision."
            }
            Self::TaskGeneration => {
                "Generate implementation task stories from the current explicitly approved feature specification."
            }
            Self::PlanReviewDisposition => {
                "Resolve one Manager disposition for a persisted independent plan-review finding. Preserve the user's goal, cite the reviewed evidence, and require fresh user confirmation after any plan change."
            }
            Self::PlanConfirmation => {
                "This card tracks the user's approval of the current immutable plan. Assess plan readiness objectively (specification completeness, answered blocking questions, traced acceptance tests) and persist the readiness checklist with the current specification revision. Do not modify plan content and never represent any approval as granted; the user approves only through the card's approval action."
            }
            Self::CodeReviewDisposition => {
                "Resolve one Manager disposition for a persisted independent code-review finding. Preserve the approved specification, make the smallest scoped repair, and require fresh verification and independent review after code changes."
            }
            Self::QaFindingDisposition => {
                "Review one persisted runtime QA finding and propose a repair within the approved requirements. Bind the proposal to the exact failed QA run and code revision; do not broaden or change approved product scope."
            }
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkStatus {
    #[default]
    Todo,
    InProgress,
    InReview,
    NeedsAttention,
    Done,
}

impl WorkStatus {
    /// Board layout projection; status remains the persisted workflow state.
    pub fn board_column(self) -> usize {
        match self {
            Self::Todo => 0,
            Self::InProgress => 1,
            Self::InReview => 2,
            Self::NeedsAttention => 3,
            Self::Done => 4,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Work {
    pub uid: String,
    pub key: String,
    pub kind: WorkKind,
    pub title: String,
    /// Immutable first user-authored goal retained as the request is refined.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_goal: Option<String>,
    pub request: String,
    pub status: WorkStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feature_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feature_uid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_uid: Option<String>,
    /// Canonical TaskIntent root that owns this planning work. For a root
    /// request this is its own stable UID; descendants keep the same UID even
    /// when their nesting and dependency relationships differ.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_intent_uid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub planning_workflow: Option<crate::core::executable_workflow::PlanningBinding>,
    /// Append-only shared history for the TaskIntent root.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub task_intent_history: Vec<TaskIntentEventV1>,
    /// Validated, task-scoped user directions retained in private local state.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub task_decisions: Vec<TaskDecisionRecordV1>,
    /// Snapshot of issue evidence selected at task creation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub github_issue_source: Option<crate::core::implementation::issue_source::GitHubIssueSource>,
    /// Explicit work cycles preserve earlier approved or released outcomes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub task_intent_cycles: Vec<TaskIntentCycleV1>,
    /// Cycle for this planning work; descendants inherit it from their parent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_intent_cycle_uid: Option<String>,
    /// Shared archive marker; history remains on the root Work record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_intent_archived_at_ms: Option<u64>,
    /// Approved Git execution intent, private to this local work item.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git_intent: Option<crate::core::git_intent::GitIntentV1>,
    /// Explicitly approved task Git intent for every selected code repository.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub git_intents: std::collections::BTreeMap<String, crate::core::git_intent::GitIntentV1>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destination_branch: Option<String>,
    /// Explicit task-owned routes; missing categories remain application defaults.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub routing_overrides:
        std::collections::BTreeMap<String, crate::persistence::harness_settings::WorkRoute>,
    /// UID of the related task whose route overrides were copied here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routing_inherited_from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follow_up_task: Option<FollowUpTaskOffer>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code_review_disposition: Option<CodeReviewFindingDispositionV1>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operational_recovery: Option<operational_recovery::RecoveryV1>,
    /// Canonical plan-approval binding for `WorkKind::PlanConfirmation` cards.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan_confirmation: Option<plan_confirmation::PlanConfirmationV1>,
    /// Bounded automatic Planner attempts for a TaskIntent liveness recovery task.
    #[serde(default, skip_serializing_if = "u8_is_zero")]
    pub liveness_recovery_attempts: u8,
    pub detail: String,
    /// Revision captured when this record was loaded; not part of legacy
    /// aggregate serialization.
    #[serde(skip)]
    pub record_revision: u64,
    /// Serialized content captured at load time so full board snapshots only
    /// write records this caller actually changed.
    #[serde(skip)]
    #[doc(hidden)]
    pub record_baseline: Option<String>,
}

fn u8_is_zero(value: &u8) -> bool {
    *value == 0
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FollowUpTaskOffer {
    pub title: String,
    pub description: String,
}

/// Match a planning record to a feature by its immutable identity.
pub(crate) fn belongs_to_feature(
    work: &Work,
    _feature_id: &str,
    feature_uid: Option<&str>,
) -> bool {
    feature_uid.is_some_and(|uid| work.feature_uid.as_deref() == Some(uid))
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WorkRecord {
    schema_version: u32,
    uid: String,
    revision: u64,
    created_at_ms: u64,
    updated_at_ms: u64,
    data: Work,
}
