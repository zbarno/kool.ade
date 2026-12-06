//! Immutable proposal and operator decision referenced by historical supersession.
#[cfg(target_os = "linux")]
use super::super::feature::ImplementationInput;
use super::super::{
    DefinitionKey, GenerationOrigin, ImplementationMigration, ObservedEvent, StoredDefinition,
    Transition, WorkflowJournal,
};
use crate::{
    artifacts::planning_store::{PlanningStore, StoreError},
    core::lifecycle::{GateActor, GateDecision, GateReceipt},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{io::Read, path::Path};
use uuid::Uuid;
mod inputs;
#[cfg(test)]
pub(in crate::core::executable_workflow) use inputs::ReplacementScope;
pub(in crate::core::executable_workflow) use inputs::RevisionInputs;

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::core::executable_workflow) struct Proposal {
    pub old_definition: DefinitionKey,
    pub old_execution: Uuid,
    pub settled_sequence: u64,
    pub old_graph_sha256: String,
    pub replacement_definition: DefinitionKey,
    pub replacement_execution: Uuid,
    pub replacement_graph_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replacement_origin_sha256: Option<String>,
    pub plan_sha256: String,
    pub git_intent_revision: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_graph_reuse: Option<TaskGraphReuse>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inputs: Option<RevisionInputs>,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::core::executable_workflow) struct TaskGraphReuse {
    pub node: String,
    pub artifact_sha256: String,
    pub input_sha256: String,
    pub repository_sha256: String,
    pub policy_sha256: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::core::executable_workflow) struct ApprovedMigration {
    pub proposal: Proposal,
    pub approval: GateReceipt,
}

pub(super) fn origin_digest(origin: &GenerationOrigin) -> Result<String, StoreError> {
    serde_json::to_vec(origin)
        .map(|bytes| format!("{:x}", Sha256::digest(bytes)))
        .map_err(|error| malformed(error.to_string()))
}

impl Proposal {
    #[cfg(target_os = "linux")]
    pub(super) fn verify_inputs(
        &self,
        store: &PlanningStore,
        predecessor: &ImplementationInput,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.plan_sha256 == predecessor.snapshot.content_hash
                && self.git_intent_revision == predecessor.git_intent.approval_revision,
            "The revision plan or repository assignment changed."
        );
        if let Some(inputs) = &self.inputs {
            let observed = RevisionInputs::read(store, self.replacement_definition, predecessor)?;
            anyhow::ensure!(
                observed.predecessor_sha256 == inputs.predecessor_sha256
                    && observed.replacement_sha256 == inputs.replacement_sha256
                    && inputs
                        .replacement_scope
                        .as_ref()
                        .is_none_or(|scope| { observed.replacement_scope.as_ref() == Some(scope) }),
                "Approved workflow revision inputs changed. Review a new proposal."
            );
        }
        Ok(())
    }

    pub(super) fn verify_replacement_scope(
        &self,
        plan_sha256: &str,
        git_intent_revision: &str,
        input_sha256: &str,
    ) -> Result<(), StoreError> {
        let (expected_plan, expected_intent) = self
            .inputs
            .as_ref()
            .and_then(|inputs| inputs.replacement_scope.as_ref())
            .map_or(
                (self.plan_sha256.as_str(), self.git_intent_revision.as_str()),
                |scope| {
                    (
                        scope.plan_sha256.as_str(),
                        scope.git_intent_revision.as_str(),
                    )
                },
            );
        if plan_sha256 != expected_plan || git_intent_revision != expected_intent {
            return Err(malformed("workflow migration approval scope changed"));
        }
        if let Some(inputs) = &self.inputs
            && input_sha256 != inputs.replacement_sha256
        {
            return Err(malformed("workflow migration approved input changed"));
        }
        Ok(())
    }

    pub(super) fn verify_replacement(
        &self,
        definition: &StoredDefinition,
    ) -> Result<(), StoreError> {
        if definition.graph.digest() != self.replacement_graph_sha256 {
            return Err(malformed("workflow migration candidate changed"));
        }
        if let Some(expected) = &self.replacement_origin_sha256 {
            let origin = definition
                .origin
                .as_ref()
                .ok_or_else(|| malformed("workflow revision generation record is missing"))?;
            if origin.execution != self.replacement_execution || origin_digest(origin)? != *expected
            {
                return Err(malformed("workflow revision generation record changed"));
            }
        }
        Ok(())
    }
    pub(in crate::core::executable_workflow) fn subject(&self) -> Result<String, StoreError> {
        serde_json::to_vec(self)
            .map(|bytes| format!("{:x}", Sha256::digest(bytes)))
            .map_err(|error| malformed(error.to_string()))
    }
}

pub(in crate::core::executable_workflow) fn relative_path(
    key: DefinitionKey,
    execution: Uuid,
    subject: &str,
) -> String {
    format!("{}/migrations/{execution}/{subject}.json", key.directory())
}

pub(in crate::core::executable_workflow) fn verify_supersession(
    store: &PlanningStore,
    key: DefinitionKey,
    event: &ObservedEvent,
    validate_candidate: bool,
) -> Result<Option<Proposal>, StoreError> {
    let Transition::Superseded {
        replacement_version,
        replacement_execution,
        migration_digest,
    } = &event.transition
    else {
        return Ok(None);
    };
    if *replacement_version <= key.version || !super::super::replay::digest(migration_digest) {
        return Err(malformed("invalid workflow migration identity"));
    }
    let path = store.resolve(Path::new(&relative_path(
        key,
        event.execution,
        migration_digest,
    )))?;
    let read_error = |source| StoreError::Io {
        path: path.clone(),
        source,
    };
    const MAX_BYTES: u64 = 64 * 1024;
    let mut bytes = Vec::new();
    std::fs::File::open(&path)
        .map_err(read_error)?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(read_error)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(malformed("workflow migration exceeds its size limit"));
    }
    let ApprovedMigration { proposal, approval } =
        serde_json::from_slice(&bytes).map_err(|error| malformed(error.to_string()))?;
    let target = DefinitionKey {
        version: *replacement_version,
        ..key
    };
    if proposal.old_definition != key
        || proposal.old_execution != event.execution
        || proposal.settled_sequence.checked_add(1) != Some(event.sequence)
        || proposal.old_graph_sha256 != event.graph_digest
        || proposal.replacement_definition != target
        || proposal.replacement_execution != *replacement_execution
        || !super::super::replay::digest(&proposal.replacement_graph_sha256)
        || !super::super::replay::digest(&proposal.plan_sha256)
        || proposal.git_intent_revision.is_empty()
        || proposal.inputs.as_ref().is_some_and(|inputs| {
            !super::super::replay::digest(&inputs.predecessor_sha256)
                || !super::super::replay::digest(&inputs.replacement_sha256)
                || inputs.replacement_scope.as_ref().is_some_and(|scope| {
                    !super::super::replay::digest(&scope.plan_sha256)
                        || scope.git_intent_revision.is_empty()
                })
        })
        || proposal.subject()? != *migration_digest
    {
        return Err(malformed("workflow migration does not match the journal"));
    }
    if approval.validate().is_err()
        || approval.actor != GateActor::User
        || approval.decision != GateDecision::Approved
        || approval.subject_uid != replacement_execution.to_string()
        || approval.subject_sha256 != *migration_digest
        || approval.evidence_refs
            != [format!(
                "user-action:activate-workflow-revision:{replacement_execution}"
            )]
    {
        return Err(malformed(
            "workflow migration lacks exact operator approval",
        ));
    }
    if validate_candidate {
        proposal.verify_replacement(&StoredDefinition::load_for_execution(store, target)?)?;
    }
    Ok(Some(proposal))
}

pub(in crate::core::executable_workflow) fn verify_active_implementation(
    store: &PlanningStore,
    key: DefinitionKey,
    execution: Uuid,
    migration: &ImplementationMigration,
    plan_sha256: &str,
    git_intent_revision: &str,
    input_sha256: &str,
) -> Result<(), StoreError> {
    let predecessor = DefinitionKey {
        version: migration.predecessor.version,
        ..key
    };
    let history =
        WorkflowJournal::open(store, predecessor, migration.predecessor.execution)?.read()?;
    let event = history
        .last()
        .ok_or_else(|| malformed("workflow migration has no predecessor fence"))?;
    let matches_replacement = matches!(
        &event.transition,
        Transition::Superseded {
            replacement_version,
            replacement_execution,
            migration_digest,
        } if *replacement_version == key.version
            && *replacement_execution == execution
            && migration_digest == &migration.proposal_sha256
    );
    if !matches_replacement {
        return Err(malformed(
            "active workflow does not match the approved replacement",
        ));
    }
    let proposal = verify_supersession(store, predecessor, event, true)?
        .ok_or_else(|| malformed("workflow migration lacks its approved proposal"))?;
    proposal.verify_replacement_scope(plan_sha256, git_intent_revision, input_sha256)
}

fn malformed(reason: impl Into<String>) -> StoreError {
    StoreError::MalformedState(reason.into())
}
