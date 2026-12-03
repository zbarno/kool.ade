//! Contracts shared by the isolated compiler, Rust validator and task details view.
mod definition;
pub mod discovery;
mod graph;
mod journal;
mod replay;
mod source;

pub use definition::{DefinitionKey, StoredDefinition};
pub use graph::{Edge, EdgeType, Node, NodeType, PlannedGraph};
pub use journal::WorkflowJournal;
pub use replay::{ExecutionView, NodeStatus, ObservedEvent, Transition};
pub use source::{SourceFile, SourceLocation, SourceSpan, WorkflowSource};

#[cfg(test)]
mod tests;

/// Persisted only on new pilot roots. Legacy work has no binding.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PlanningBinding {
    pub execution: uuid::Uuid,
    pub stage: PlanningStage,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum PlanningStage {
    Generating,
    Running,
    Review { subject: String },
    NeedsAttention,
    Finished,
}
