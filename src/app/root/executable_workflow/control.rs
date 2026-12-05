pub(in crate::app::root) mod cancellation;
use super::*;
use crate::{
    artifacts::planning_store::PlanningStore,
    core::{
        executable_workflow::{ObservedEvent, Transition, WorkflowJournal},
        planning_work::Work,
    },
};

pub(super) fn dispatch_allowed(store: &PlanningStore, work: &Work) -> anyhow::Result<bool> {
    let Some(binding) = &work.planning_workflow else {
        return Ok(false);
    };
    let key = DefinitionKey {
        task_intent: Uuid::parse_str(&work.uid)?,
        phase: binding.stage.phase(),
        version: std::num::NonZeroU32::MIN,
    };
    let journal = match WorkflowJournal::open(store, key, binding.execution) {
        Ok(journal) => journal,
        Err(crate::artifacts::planning_store::StoreError::Io { source, .. })
            if source.kind() == std::io::ErrorKind::NotFound
                && matches!(
                    binding.stage,
                    PlanningStage::Generating
                        | PlanningStage::PlanApproved
                        | PlanningStage::AwaitingAuthorRoute { .. }
                ) =>
        {
            let history = format!("{}/executions/{}", key.directory(), binding.execution);
            anyhow::ensure!(
                store.list_files(history)?.is_empty(),
                "Recorded execution is missing its workflow definition"
            );
            return Ok(true);
        }
        Err(error) => return Err(error.into()),
    };
    let events = journal.read()?;
    Ok(events
        .iter()
        .rev()
        .find_map(|e| match e.transition {
            Transition::Paused | Transition::Cancelled { .. } => Some(false),
            Transition::Resumed => Some(true),
            _ => None,
        })
        .unwrap_or(true))
}

pub(in crate::app::root) fn set_paused(
    project: &mut Project,
    key: DefinitionKey,
    execution: Uuid,
    observed: u64,
    pause: bool,
) -> anyhow::Result<()> {
    let store = &project.state.planning_store;
    let work = crate::core::planning_work::load_one(store, key.task_intent)?;
    let binding = work
        .planning_workflow
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("Workflow unavailable"))?;
    anyhow::ensure!(
        key.version == std::num::NonZeroU32::MIN
            && key.phase == binding.stage.phase()
            && binding.execution == execution
            && work.task_intent_archived_at_ms.is_none()
            && !crate::persistence::cancelled_work::load(store)?
                .contains(&crate::persistence::cancelled_work::planning_id(&work.uid)),
        "This workflow is no longer current"
    );
    if !pause {
        StoredDefinition::load_for_execution(store, key)?;
        if binding.template == PlanningTemplate::Feature {
            let intent = work
                .git_intents
                .get("root")
                .ok_or_else(|| anyhow::anyhow!("Missing repository assignment"))?;
            intent.validate()?;
            anyhow::ensure!(
                binding.git_intent_revision.as_ref() == Some(&intent.approval_revision),
                "The approved repository assignment changed"
            );
        }
        if key.phase == SourceFile::Implementation {
            feature::checked_input(store, key, execution)?;
        }
    }
    let journal = WorkflowJournal::open(store, key, execution)?;
    let events = journal.read()?;
    let last = events
        .last()
        .filter(|event| event.sequence == observed)
        .ok_or_else(|| anyhow::anyhow!("Workflow changed. Inspect the latest event."))?;
    journal.append(ObservedEvent {
        transition: if pause {
            Transition::Paused
        } else {
            Transition::Resumed
        },
        sequence: observed + 1,
        observed_at: chrono::Utc::now(),
        ..last.clone()
    })?;
    project.activity.planning_workflow.next_tick = None;
    Ok(())
}
