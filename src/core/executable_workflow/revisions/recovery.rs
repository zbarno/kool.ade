//! Finish an approved revision after the predecessor records its durable fence.
use super::super::{
    DefinitionKey, ImplementationMigration, ObservedEvent, PlanningRun, PlanningStage, SourceFile,
    StoredDefinition, Transition, WorkflowJournal,
};
use crate::{
    artifacts::planning_store::{PlanningStore, StoreError},
    core::planning_work::{Work, WorkStatus, load_one, record_changes},
};
use uuid::Uuid;

pub(crate) fn recover(store: &PlanningStore, observed: &Work) -> anyhow::Result<Option<Work>> {
    let Some(expected) = observed.planning_workflow.as_ref() else {
        return Ok(None);
    };
    let Some(pending) = &expected.pending_implementation_migration else {
        return Ok(None);
    };
    let task = Uuid::parse_str(&observed.uid)?;
    let _guard = crate::core::writer_gate::acquire();
    let mut current = load_one(store, task)?;
    if current.planning_workflow.as_ref() != Some(expected) {
        return Ok(Some(current));
    }
    if current.task_intent_archived_at_ms.is_some()
        || crate::persistence::cancelled_work::load(store)?.contains(
            &crate::persistence::cancelled_work::planning_id(&current.uid),
        )
    {
        return Ok(None);
    }
    anyhow::ensure!(
        expected.stage.phase() == SourceFile::Implementation,
        "revision has no active implementation to replace"
    );
    let (before, old_execution) = expected.phase_run(task, SourceFile::Implementation);
    let journal = WorkflowJournal::open(store, before, old_execution)?;
    let mut events = journal.read()?;
    if !matches!(
        events.last().map(|event| &event.transition),
        Some(Transition::Superseded { .. })
    ) {
        let proposal =
            super::approval::load_proposal(store, before, old_execution)?.ok_or_else(|| {
                anyhow::anyhow!("The approved workflow revision proposal is unavailable.")
            })?;
        anyhow::ensure!(
            proposal.subject()? == pending.proposal_sha256
                && proposal.replacement_execution == pending.execution
                && proposal.replacement_definition.version == pending.version,
            "The approved replacement changed before activation."
        );
        let inputs =
            super::replan::inputs(store, before, old_execution, proposal.settled_sequence)?;
        proposal.verify_inputs(store, inputs.predecessor())?;
        proposal.verify_replacement_scope(
            &inputs.replacement.snapshot.content_hash,
            &inputs.replacement.git_intent.approval_revision,
            &inputs.replacement.sha256()?,
        )?;
        journal.append(super::approval::fence(&proposal, &pending.proposal_sha256)?)?;
        events = journal.read()?;
    }
    let Some(event) = events.last() else {
        return Ok(None);
    };
    let Transition::Superseded {
        replacement_version,
        replacement_execution,
        migration_digest,
    } = &event.transition
    else {
        return Ok(None);
    };
    anyhow::ensure!(
        *replacement_version == pending.version
            && *replacement_execution == pending.execution
            && migration_digest == &pending.proposal_sha256,
        "workflow revision no longer matches the predecessor fence"
    );
    let candidate = DefinitionKey {
        version: pending.version,
        ..before
    };
    let migration = ImplementationMigration {
        version: pending.version,
        predecessor: PlanningRun {
            version: before.version,
            execution: old_execution,
        },
        proposal_sha256: pending.proposal_sha256.clone(),
    };

    // Recheck live authorization before writing a new binding. The old
    // execution remains fenced if the plan, assignment or policy has changed.
    let proposal = super::migration::verify_supersession(store, before, event, true)?
        .ok_or_else(|| anyhow::anyhow!("The approved replacement is unavailable."))?;
    let inputs = super::replan::inputs(store, before, old_execution, proposal.settled_sequence)?;
    proposal.verify_inputs(store, inputs.predecessor())?;
    let input = inputs.replacement;
    super::migration::verify_active_implementation(
        store,
        candidate,
        pending.execution,
        &migration,
        &input.snapshot.content_hash,
        &input.git_intent.approval_revision,
        &input.sha256()?,
    )?;
    let definition = StoredDefinition::load_for_execution(store, candidate)?;
    let journal = WorkflowJournal::open(store, candidate, pending.execution)?;
    prepare_paused_journal(&journal, pending.execution, definition.graph.digest())?;
    seal_input(store, candidate, &serde_json::to_vec(&input)?)?;

    let binding = current
        .planning_workflow
        .as_mut()
        .expect("verified unchanged workflow binding");
    binding.approved_planning_run = Some(
        binding
            .pending_planning_run
            .take()
            .unwrap_or_else(|| binding.approved_plan_run()),
    );
    if binding.git_intent_revision.as_ref() != Some(&input.git_intent.approval_revision) {
        binding.git_intent_revision = Some(input.git_intent.approval_revision.clone());
        current.source_branch = Some(input.git_intent.source_ref.clone());
        current.destination_branch = Some(input.git_intent.destination_ref.clone());
        current.git_intent = Some(input.git_intent.clone());
        current
            .git_intents
            .insert(input.git_intent.repository_id.clone(), input.git_intent);
    }
    binding.execution = pending.execution;
    binding.implementation_migration = Some(migration);
    binding.pending_implementation_migration = None;
    binding.stage = PlanningStage::ImplementationPlanned;
    current.status = WorkStatus::InProgress;
    current.detail = format!(
        "Workflow version {} is paused and ready to inspect.",
        candidate.version
    );
    let (changes, checks) = record_changes(store, &[current])?;
    store.transaction_with_record_revisions(&changes, &checks)?;
    Ok(Some(load_one(store, task)?))
}

fn prepare_paused_journal(
    journal: &WorkflowJournal<'_>,
    execution: Uuid,
    graph_digest: &str,
) -> anyhow::Result<()> {
    let record = |sequence, transition| ObservedEvent {
        schema_version: 1,
        execution,
        graph_digest: graph_digest.into(),
        sequence,
        observed_at: chrono::Utc::now(),
        transition,
    };
    let events = journal.read()?;
    match events.as_slice() {
        [] => {
            journal.append(record(1, Transition::Activated))?;
            journal.append(record(2, Transition::Paused))?;
        }
        [event] if matches!(event.transition, Transition::Activated) => {
            journal.append(record(2, Transition::Paused))?;
        }
        [first, second]
            if matches!(first.transition, Transition::Activated)
                && matches!(second.transition, Transition::Paused) => {}
        _ => anyhow::bail!("replacement workflow already contains execution results"),
    }
    Ok(())
}

fn seal_input(store: &PlanningStore, key: DefinitionKey, bytes: &[u8]) -> anyhow::Result<()> {
    let path = format!("{}/approved-input.json", key.directory());
    match store.atomic_create(&path, bytes) {
        Ok(()) => Ok(()),
        Err(StoreError::Io { source, .. })
            if source.kind() == std::io::ErrorKind::AlreadyExists =>
        {
            anyhow::ensure!(
                store.read(path)? == bytes,
                "replacement implementation input changed"
            );
            Ok(())
        }
        Err(error) => Err(error.into()),
    }
}

#[cfg(test)]
mod tests;
