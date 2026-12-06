//! Approved input identities for both sides of the migration.
use serde::{Deserialize, Serialize};
#[cfg(target_os = "linux")]
use {
    super::{DefinitionKey, ImplementationInput, PlanningStore},
    sha2::{Digest, Sha256},
};
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::core::executable_workflow) struct RevisionInputs {
    pub predecessor_sha256: String,
    pub replacement_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replacement_scope: Option<ReplacementScope>,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::core::executable_workflow) struct ReplacementScope {
    pub plan_sha256: String,
    pub git_intent_revision: String,
}

#[cfg(target_os = "linux")]
impl RevisionInputs {
    pub(in crate::core::executable_workflow::revisions) fn read(
        store: &PlanningStore,
        replacement: DefinitionKey,
        predecessor: &ImplementationInput,
    ) -> anyhow::Result<Self> {
        let path = format!("{}/approved-input.json", replacement.directory());
        let bytes = store.read(path)?;
        let input: ImplementationInput = serde_json::from_slice(&bytes)?;
        anyhow::ensure!(
            input.task_intent == replacement.task_intent
                && input.task_intent == predecessor.task_intent,
            "The replacement plan belongs to another TaskIntent."
        );
        input.git_intent.validate()?;
        Ok(Self {
            predecessor_sha256: predecessor.sha256()?,
            replacement_sha256: format!("{:x}", Sha256::digest(&bytes)),
            replacement_scope: Some(ReplacementScope {
                plan_sha256: input.snapshot.content_hash,
                git_intent_revision: input.git_intent.approval_revision,
            }),
        })
    }
}
