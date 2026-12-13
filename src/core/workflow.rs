//! Interview readiness, explicit task-generation consent, and detailed story validation.
use crate::core::{state::PlannerState, validation::NormalizedTurn};
use crate::harness::TurnEnvelope;
use serde::{Deserialize, Serialize};

mod brief_target;
mod comparison_record;
#[cfg(test)]
#[path = "workflow/contract_tests.rs"]
mod contract_tests;
mod feature_approval;
mod outline_validation;
mod preparation;
mod story_validation;
pub use comparison_record::{PlanComparisonRecord, PlanComparisonStatus};
pub use outline_validation::validate_outline;
use story_validation::validate_stories;
pub use story_validation::{descriptive_title, story_detail_errors};

pub(crate) fn task_generation_blocker_in_scope(
    state: &PlannerState,
    feature_id: Option<&str>,
    item: &crate::domain::OpenItem,
) -> bool {
    preparation::blocker_in_scope(state, feature_id, item)
}

pub const WORKFLOW_FILE: &str = crate::artifacts::layout::store::WORKFLOW;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TurnPurpose {
    #[default]
    Interview,
    /// Apply a persisted independent-review verdict to a specific plan candidate.
    PlanRemediation,
    /// Answer an investigative question without creating a feature spec.
    Question,
    /// Refresh a stale brief for an already authorized generation action.
    ReviewForGeneration,
    GenerateTasks,
    ComparePlans,
    /// Recompute the persisted readiness assessment from the plan document.
    ReadinessEvaluation,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InterviewBrief {
    #[serde(alias = "feature_name")]
    pub feature_name: String,
    pub problem: String,
    pub goal: String,
    #[serde(alias = "target_users")]
    pub target_users: String,
    #[serde(alias = "intended_outcome")]
    pub intended_outcome: String,
    #[serde(alias = "success_criteria")]
    pub success_criteria: Vec<String>,
    #[serde(alias = "in_scope")]
    pub in_scope: Vec<String>,
    #[serde(alias = "out_of_scope")]
    pub out_of_scope: Vec<String>,
    pub constraints: Vec<String>,
    #[serde(alias = "ready_for_tasks")]
    pub ready_for_tasks: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Workflow {
    pub brief: Option<InterviewBrief>,
    /// The exact specification the readiness assessment covers.
    pub reviewed_specification: Option<String>,
    pub task_batches: Vec<TaskBatchRef>,
    #[serde(default)]
    pub approved_features: std::collections::BTreeMap<String, String>,
    /// Authoritative plan comparison lifecycle, keyed by stable feature ID.
    #[serde(default)]
    pub plan_comparisons: std::collections::BTreeMap<String, PlanComparisonRecord>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub feature_git_intents: std::collections::BTreeMap<
        String,
        std::collections::BTreeMap<String, crate::core::git_intent::GitIntentV1>,
    >,
    /// Explicit repository choices for task generation without a published feature identity.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub standalone_task_git_intents:
        std::collections::BTreeMap<String, crate::core::git_intent::GitIntentV1>,
    /// Per-record concurrency metadata loaded from normalized workflow files.
    /// These fields are intentionally absent from serialized workflow data.
    #[serde(skip)]
    #[doc(hidden)]
    pub record_revisions: std::collections::BTreeMap<String, u64>,
    #[serde(skip)]
    #[doc(hidden)]
    pub record_baselines: std::collections::BTreeMap<String, String>,
    #[serde(skip)]
    #[doc(hidden)]
    pub feature_record_ids: std::collections::BTreeMap<String, String>,
}

impl PartialEq for Workflow {
    fn eq(&self, other: &Self) -> bool {
        self.brief == other.brief
            && self.reviewed_specification == other.reviewed_specification
            && self.task_batches == other.task_batches
            && self.approved_features == other.approved_features
            && self.plan_comparisons == other.plan_comparisons
            && self.feature_git_intents == other.feature_git_intents
            && self.standalone_task_git_intents == other.standalone_task_git_intents
    }
}

impl Eq for Workflow {}

/// Convenience projection for source/destination fields on executable task metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BranchTargets {
    pub source: String,
    pub destination: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskBatchRef {
    /// Koolade-owned immutable identity. Missing only in legacy workflow data.
    #[serde(default)]
    pub identity: Option<crate::domain::ArtifactIdentity>,
    pub feature: String,
    pub directory: String,
    pub count: usize,
    /// Creation order across feature-scoped workflow records.
    #[serde(default)]
    pub created_at_ms: u64,
}

fn default_repository() -> String {
    String::new()
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TaskStory {
    /// Stable identity assigned by the approved TaskGraphV1, when generated by
    /// the decomposer. Legacy task generation leaves this unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub graph_uid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_sha: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub concurrency_risks: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parallelizable: Option<bool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub approved_requirement_ids: Vec<String>,
    pub title: String,
    #[serde(default = "default_repository", alias = "target_repository")]
    pub target_repository: String,
    pub intent: String,
    pub goal: String,
    pub context: String,
    #[serde(alias = "technical_design")]
    pub technical_design: Vec<String>,
    #[serde(alias = "verification_commands")]
    pub verification_commands: Vec<String>,
    #[serde(alias = "user_story")]
    pub user_story: String,
    pub purpose: String,
    /// One-based references into the approved brief, checked for full coverage.
    #[serde(alias = "scope_items")]
    pub scope_items: Vec<usize>,
    #[serde(alias = "success_criteria")]
    pub success_criteria: Vec<usize>,
    pub dependencies: Vec<usize>,
    #[serde(default, alias = "parent_task_index")]
    pub parent_task_index: Option<usize>,
    #[serde(alias = "affected_files")]
    pub affected_files: Vec<String>,
    #[serde(alias = "implementation_steps")]
    pub implementation_steps: Vec<String>,
    #[serde(alias = "acceptance_criteria")]
    pub acceptance_criteria: Vec<String>,
    #[serde(alias = "test_plan")]
    pub test_plan: Vec<String>,
    #[serde(alias = "edge_cases")]
    pub edge_cases: Vec<String>,
    #[serde(alias = "rollout_notes")]
    pub rollout_notes: String,
    #[serde(alias = "definition_of_done")]
    pub definition_of_done: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TaskOutline {
    pub title: String,
    pub purpose: String,
    #[serde(alias = "target_repository")]
    pub target_repository: String,
    #[serde(alias = "scope_items")]
    pub scope_items: Vec<usize>,
    #[serde(alias = "success_criteria")]
    pub success_criteria: Vec<usize>,
    pub dependencies: Vec<usize>,
    #[serde(default, alias = "parent_task_index")]
    pub parent_task_index: Option<usize>,
}

#[derive(Debug, Clone)]
pub struct TaskBatch {
    pub brief: InterviewBrief,
    pub specification: String,
    pub feature_id: Option<String>,
    pub contract: Option<crate::core::contract_snapshot::BatchContract>,
    pub repository_git_intents:
        std::collections::BTreeMap<String, crate::core::git_intent::GitIntentV1>,
    pub task_routing: TaskRoutingSnapshot,
    pub stories: Vec<TaskStory>,
}

impl TaskBatch {
    pub fn git_intent_for_story(
        &self,
        repository_id: &str,
        source_sha: &str,
        parent_task_uid: Option<&str>,
    ) -> anyhow::Result<crate::core::git_intent::GitIntentV1> {
        let approved = self
            .repository_git_intents
            .get(repository_id)
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "Task generation has no approved Git intent for repository {repository_id}"
                )
            })?;
        approved.validate()?;
        anyhow::ensure!(
            approved.repository_id == repository_id,
            "Approved Git intent repository does not match generated task repository"
        );
        anyhow::ensure!(
            approved.source_sha == source_sha,
            "Generated task source SHA does not match its approved repository intent"
        );
        match parent_task_uid {
            Some(uid) => approved.inherited_by(uid.to_owned()),
            None => Ok(approved.clone()),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskRoutingSnapshot {
    pub overrides:
        std::collections::BTreeMap<String, crate::persistence::harness_settings::WorkRoute>,
    pub source_work_uid: Option<String>,
    pub inherited_from: Option<String>,
}

pub use feature_approval::{
    approve_feature, approve_feature_if_current, approve_feature_if_current_with_revision,
    approve_feature_if_current_with_snapshot_with_revision, feature_approval_lapsed,
    feature_approved, feature_contract, record_plan_arbitration_if_current,
    record_plan_review_if_current,
};
pub(crate) use feature_approval::{native_approved_snapshot, task_generation_approved};

impl Workflow {
    pub fn ready(&self, specification: Option<&str>) -> bool {
        self.brief.as_ref().is_some_and(|b| b.ready_for_tasks)
            && specification.is_some_and(|s| !s.trim().is_empty())
            && self.reviewed_specification.as_deref() == specification
    }
}

/// Scan `text` for stable `F<number>` and legacy `CHG-nnn` feature
/// identifiers, de-duplicated and sorted. Prose that embeds no id (legacy MVP
/// batches) yields an empty list and grandfathers through identity checks.
pub fn feature_ids_in(text: &str) -> Vec<String> {
    let mut ids = std::collections::BTreeSet::new();
    for token in text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-')) {
        if crate::artifacts::product_docs::valid_feature_id(token) {
            ids.insert(token.to_string());
        }
    }
    ids.into_iter().collect()
}

pub use brief_target::{brief_target_problem, brief_target_problem_with_store};

pub use preparation::prepare;
use preparation::substantive;

#[cfg(test)]
#[path = "workflow/tests.rs"]
mod tests;
