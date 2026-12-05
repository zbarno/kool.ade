//! Attribution for model calls owned by one immutable workflow definition and execution.
use super::DefinitionKey;
use crate::harness::ModelCallUsage;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind", deny_unknown_fields)]
pub enum ProviderOperation {
    Generate { attempt: u32 },
    Revise { attempt: u32 },
    Draft { node: String },
    Reconcile { node: String },
    PreparePullRequest { node: String },
    AggregateReview { node: String },
    ValidationRepair { node: String, failed_attempt: usize },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderAttempt {
    pub definition: DefinitionKey,
    pub execution: Uuid,
    pub operation: ProviderOperation,
}

impl ProviderAttempt {
    pub(crate) fn directory(&self) -> String {
        let root = self.definition.directory();
        let execution = self.execution;
        match &self.operation {
            ProviderOperation::Generate { attempt } => {
                format!("{root}/generation/{execution}/{attempt}")
            }
            ProviderOperation::Revise { attempt } => {
                format!("{root}/revision-generation/{execution}/{attempt}")
            }
            ProviderOperation::Draft { node } => format!("{root}/invocations/{execution}/{node}/1"),
            ProviderOperation::Reconcile { node } => {
                format!("{root}/results/{execution}/{node}/attempt")
            }
            ProviderOperation::AggregateReview { node } => {
                format!("{root}/results/{execution}/{node}/attempt-1")
            }
            ProviderOperation::ValidationRepair {
                node,
                failed_attempt,
            } => format!("{root}/results/{execution}/{node}/attempt-{failed_attempt}"),
            ProviderOperation::PreparePullRequest { node } => {
                format!("{root}/results/{execution}/{node}/pr-preparer")
            }
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InvocationUsage {
    pub schema_version: u16,
    pub project: Uuid,
    pub attempt: ProviderAttempt,
    pub harness: String,
    pub provider: Option<String>,
    pub requested_model: Option<String>,
    pub selected_model: Option<String>,
    pub started_at: DateTime<Utc>,
    pub ended_at: DateTime<Utc>,
    pub duration_ms: u64,
    pub outcome: InvocationOutcome,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub prices:
        std::collections::BTreeMap<String, crate::persistence::telemetry::pricing::AppliedPrice>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pricing_diagnostic: Option<String>,
    pub calls: Vec<ModelCallUsage>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InvocationOutcome {
    Succeeded,
    Failed,
    Cancelled,
}

mod history;
pub use history::{AttemptUsage, UsageEvidence, load};

pub mod children;
