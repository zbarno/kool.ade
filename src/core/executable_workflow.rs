//! Contracts shared by the isolated compiler, Rust validator and task details view.
mod definition;
pub mod discovery;
pub mod feature;
mod graph;
mod journal;
mod replay;
pub mod revisions;
mod source;
pub mod usage;

pub use definition::{DefinitionKey, GenerationOrigin, StoredDefinition};
pub use graph::{Edge, EdgeType, Node, NodeType, PlannedGraph};
pub use journal::WorkflowJournal;
pub use replay::{
    ChildState, ExecutionView, NodeStatus, ObservedEvent, ReviewedPlan, RunControl, Transition,
};
pub use source::{SourceFile, SourceLocation, SourceSpan, WorkflowSource};

#[cfg(test)]
mod tests;

/// Identity of a particular planning execution.
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PlanningRun {
    pub version: std::num::NonZeroU32,
    pub execution: uuid::Uuid,
}

/// Links the active implementation to the exact fenced predecessor.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ImplementationMigration {
    pub version: std::num::NonZeroU32,
    pub predecessor: PlanningRun,
    pub proposal_sha256: String,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PendingImplementationMigration {
    pub version: std::num::NonZeroU32,
    pub execution: uuid::Uuid,
    pub proposal_sha256: String,
}

/// Persisted only on new pilot roots. Legacy work has no binding.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PlanningBinding {
    pub execution: uuid::Uuid,
    pub stage: PlanningStage,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approved_planning_run: Option<PlanningRun>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_planning_run: Option<PlanningRun>,
    /// Feature identities retained for historical TaskIntent evidence only.
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub prior_feature_uids: std::collections::BTreeSet<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub implementation_migration: Option<ImplementationMigration>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_implementation_migration: Option<PendingImplementationMigration>,
    #[serde(default)]
    pub template: PlanningTemplate,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git_intent_revision: Option<String>,
}

impl PlanningBinding {
    pub(crate) fn phase_run(
        &self,
        task_intent: uuid::Uuid,
        phase: SourceFile,
    ) -> (DefinitionKey, uuid::Uuid) {
        let run = match phase {
            SourceFile::Planning => self.planning_run(),
            SourceFile::Implementation => PlanningRun {
                version: self
                    .implementation_migration
                    .as_ref()
                    .map_or(std::num::NonZeroU32::MIN, |migration| migration.version),
                execution: self.execution,
            },
        };
        (
            DefinitionKey {
                task_intent,
                phase,
                version: run.version,
            },
            run.execution,
        )
    }

    pub(crate) fn planning_run(&self) -> PlanningRun {
        self.pending_planning_run
            .unwrap_or_else(|| self.approved_plan_run())
    }

    pub(crate) fn approved_plan_run(&self) -> PlanningRun {
        // Existing tasks used a single execution for both phases at version 1.
        self.approved_planning_run.unwrap_or(PlanningRun {
            version: std::num::NonZeroU32::MIN,
            execution: self.execution,
        })
    }
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum PlanningStage {
    Generating,
    AwaitingAuthorRoute {
        phase: SourceFile,
        reason: String,
    },
    Running,
    Review {
        subject: String,
    },
    PlanReviewReady {
        node: String,
        subject: String,
    },
    NativePlanReview {
        node: String,
        subject: String,
    },
    AwaitingPlanApproval {
        node: String,
        subject: String,
    },
    PlanApproved,
    ImplementationPlanned,
    WorkspacePrepared,
    Decomposing,
    TasksGenerated,
    ImplementingTasks,
    WorkIntegrated,
    WorkValidated,
    WorkReviewed,
    AwaitingRuntimeQa,
    RuntimeQaRecipeAttention {
        revision: u64,
        reason: String,
    },
    RuntimeQaArtifactsReady,
    RuntimeQaReported {
        outcome: crate::runtime_qa::QaOutcome,
    },
    AwaitingChildCompletion {
        remaining: usize,
    },
    SpecificationReconciled,
    AwaitingPublication {
        subject: String,
    },
    PublicationPending {
        subject: String,
        reason: String,
    },
    PullRequestOpened {
        url: String,
    },
    SpecificationFindings {
        sequence: u64,
    },
    ReviewFindings,
    ValidationRepairPending,
    AwaitingRepairRoute {
        reason: String,
    },
    ValidationFailed,
    NeedsAttention,
    Finished,
}

impl PlanningStage {
    pub fn phase(&self) -> SourceFile {
        use PlanningStage::*;
        match self {
            AwaitingAuthorRoute { phase, .. } => *phase,
            Generating
            | Running
            | Review { .. }
            | PlanReviewReady { .. }
            | NativePlanReview { .. }
            | AwaitingPlanApproval { .. }
            | Finished => SourceFile::Planning,
            _ => SourceFile::Implementation,
        }
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn reconciling_specification(&self) -> bool {
        matches!(
            self,
            Self::RuntimeQaReported {
                outcome: crate::runtime_qa::QaOutcome::Pass
            } | Self::AwaitingChildCompletion { .. }
                | Self::SpecificationFindings { .. }
        )
    }
    pub(crate) fn configuring_runtime_qa(&self) -> bool {
        matches!(
            self,
            Self::AwaitingRuntimeQa | Self::RuntimeQaRecipeAttention { .. }
        )
    }
}

#[derive(Clone, Copy, Debug, Default, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PlanningTemplate {
    #[default]
    Discovery,
    Feature,
}

impl PlanningTemplate {
    pub fn id(self) -> &'static str {
        match self {
            Self::Discovery => discovery::TEMPLATE,
            Self::Feature => "feature-planning-v1",
        }
    }
}
