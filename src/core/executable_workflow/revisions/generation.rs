//! The observed, settled implementation checkpoint supplied to Man.ager.
use super::{
    super::{DefinitionKey, ExecutionView, SourceFile, StoredDefinition, WorkflowJournal, feature},
    approval::proposal_path,
    migration::{Proposal, RevisionInputs},
    replan,
};
use crate::artifacts::planning_store::PlanningStore;
use std::path::Path;
use uuid::Uuid;

pub(crate) struct RevisionCheckpoint {
    pub key: DefinitionKey,
    pub execution: Uuid,
    pub(super) last_sequence: u64,
    definition_sha256: String,
    node_summary: String,
    pub reason: String,
}

impl RevisionCheckpoint {
    pub(crate) fn capture(
        store: &PlanningStore,
        key: DefinitionKey,
        execution: Uuid,
        reason: &str,
    ) -> anyhow::Result<Self> {
        anyhow::ensure!(
            key.phase == SourceFile::Implementation,
            "Only active implementation workflows can be revised."
        );
        let definition = StoredDefinition::load(store, key)?;
        let event_list = WorkflowJournal::open(store, key, execution)?.read()?;
        let view = ExecutionView::replay(&definition.graph, execution, &event_list)
            .map_err(anyhow::Error::msg)?;
        view.check_revision_checkpoint()
            .map_err(anyhow::Error::msg)?;
        Ok(Self {
            key,
            execution,
            last_sequence: event_list
                .last()
                .ok_or_else(|| anyhow::anyhow!("Workflow checkpoint is unavailable."))?
                .sequence,
            definition_sha256: definition.graph.digest().to_owned(),
            reason: reason.to_owned(),
            node_summary: definition
                .graph
                .nodes()
                .iter()
                .take(32)
                .map(|node| format!("{} ({:?})", node.node_id, node.node_type))
                .collect::<Vec<_>>()
                .join(", "),
        })
    }

    pub(crate) fn current_inputs(
        &self,
        store: &PlanningStore,
    ) -> anyhow::Result<feature::ImplementationInput> {
        Ok(self.inputs(store)?.replacement)
    }

    fn inputs(&self, store: &PlanningStore) -> anyhow::Result<replan::Inputs> {
        let work = crate::core::planning_work::load_one(store, self.key.task_intent)?;
        anyhow::ensure!(
            work.task_intent_archived_at_ms.is_none()
                && !crate::persistence::cancelled_work::load(store)?
                    .contains(&crate::persistence::cancelled_work::planning_id(&work.uid))
                && work.planning_workflow.as_ref().is_some_and(|binding| {
                    binding.stage.phase() == self.key.phase
                        && binding.phase_run(self.key.task_intent, self.key.phase)
                            == (self.key, self.execution)
                        && binding.pending_implementation_migration.is_none()
                }),
            "The workflow is no longer available for revision."
        );
        let current = Self::capture(store, self.key, self.execution, &self.reason)?;
        anyhow::ensure!(
            current.last_sequence == self.last_sequence
                && current.definition_sha256 == self.definition_sha256,
            "Workflow changed during revision generation."
        );
        replan::inputs(store, self.key, self.execution, self.last_sequence)
    }

    pub(crate) fn summary(&self) -> String {
        format!(
            "Revise implementation workflow version {} from settled event {} (graph {}). Preserve the approved plan and all required gates. Prior node identities and types: {}.",
            self.key.version, self.last_sequence, self.definition_sha256, self.node_summary
        )
    }

    pub(crate) fn save_proposal(
        &self,
        store: &PlanningStore,
        repo: &Path,
        replacement_definition: DefinitionKey,
        replacement_execution: Uuid,
        expected_input: &feature::ImplementationInput,
    ) -> anyhow::Result<()> {
        let _guard = crate::core::writer_gate::acquire();
        let expected_revision = store.revision()?;
        let current = self.inputs(store)?;
        anyhow::ensure!(
            &current.replacement == expected_input,
            "The revision plan or repository assignment changed before saving."
        );
        let replacement = StoredDefinition::load_for_execution(store, replacement_definition)?;
        let prior = StoredDefinition::load(store, self.key)?;
        let predecessor = current.predecessor();
        let task_graph_reuse = if predecessor == &current.replacement {
            feature::decomposition::qualify_reuse(
                store,
                repo,
                (self.key, self.execution),
                &prior,
                &replacement,
                predecessor,
            )?
        } else {
            None
        };
        let origin = replacement.origin.as_ref().ok_or_else(|| {
            anyhow::anyhow!("The replacement workflow has no Man.ager generation record.")
        })?;
        anyhow::ensure!(
            origin.execution == replacement_execution && origin.reason == self.reason,
            "The replacement workflow generation record changed."
        );
        let inputs = RevisionInputs::read(store, replacement_definition, predecessor)?;
        anyhow::ensure!(
            inputs.replacement_sha256 == current.replacement.sha256()?,
            "The sealed revision input disagrees with the authorized plan or repository."
        );
        let proposal = Proposal {
            old_definition: self.key,
            old_execution: self.execution,
            settled_sequence: self.last_sequence,
            old_graph_sha256: self.definition_sha256.clone(),
            replacement_definition,
            replacement_execution,
            replacement_graph_sha256: replacement.graph.digest().to_owned(),
            replacement_origin_sha256: Some(super::migration::origin_digest(origin)?),
            plan_sha256: predecessor.snapshot.content_hash.clone(),
            git_intent_revision: predecessor.git_intent.approval_revision.clone(),
            task_graph_reuse,
            inputs: Some(inputs),
        };
        store.transaction(
            &[(
                proposal_path(self.key, self.execution),
                serde_json::to_vec(&proposal)?,
            )],
            Some(&expected_revision),
        )?;
        Ok(())
    }
}
