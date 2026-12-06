//! Retry a settled infrastructure or incomplete QA outcome within the same graph node.
use super::*;
use crate::core::{
    executable_workflow::{PlanningBinding, Transition, WorkflowJournal},
    planning_work::Work,
};
use crate::runtime_qa::QaOutcome;

fn eligible(binding: &PlanningBinding) -> bool {
    binding.pending_planning_run.is_none()
        && binding.pending_implementation_migration.is_none()
        && matches!(
            binding.stage,
            PlanningStage::RuntimeQaReported {
                outcome: QaOutcome::Incomplete | QaOutcome::InfrastructureBlocked
            }
        )
}

pub(in crate::app::root) fn request(
    project: &mut Project,
    key: DefinitionKey,
    execution: Uuid,
) -> anyhow::Result<()> {
    let work =
        crate::core::planning_work::load_one(&project.state.planning_store, key.task_intent)?;
    let binding = work
        .planning_workflow
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("Workflow is unavailable"))?;
    anyhow::ensure!(
        key.phase == SourceFile::Implementation
            && binding.phase_run(key.task_intent, key.phase) == (key, execution)
            && eligible(binding)
            && available(project, &work)?,
        "This workflow is no longer awaiting a Runtime QA retry"
    );
    if !prepared(project, key, execution)? {
        feature::qa::retry::prepare(&project.state.planning_store, key, execution)?;
    }
    let updated = project_retry(project, &work, binding)?;
    anyhow::ensure!(
        updated
            .planning_workflow
            .as_ref()
            .is_some_and(|binding| binding.stage == PlanningStage::RuntimeQaArtifactsReady),
        "The workflow changed before the retry could be scheduled"
    );
    if let Some(current) = project
        .planning_work
        .iter_mut()
        .find(|current| current.uid == updated.uid)
    {
        *current = updated;
    }
    project
        .activity
        .planning_workflow
        .group_checks
        .remove(&execution);
    project.activity.planning_workflow.next_tick = None;
    Ok(())
}

pub(super) fn recover(project: &mut Project) -> anyhow::Result<()> {
    for index in 0..project.planning_work.len() {
        let work = &project.planning_work[index];
        let Some(binding) = work
            .planning_workflow
            .as_ref()
            .filter(|binding| eligible(binding))
        else {
            continue;
        };
        if !available(project, work)? {
            continue;
        }
        let (key, execution) =
            binding.phase_run(Uuid::parse_str(&work.uid)?, SourceFile::Implementation);
        if prepared(project, key, execution)? {
            let updated = project_retry(project, work, binding)?;
            project.planning_work[index] = updated;
        }
    }
    Ok(())
}

fn available(project: &Project, work: &Work) -> anyhow::Result<bool> {
    let store = &project.state.planning_store;
    Ok(work.task_intent_archived_at_ms.is_none()
        && !crate::persistence::cancelled_work::load(store)?
            .contains(&crate::persistence::cancelled_work::planning_id(&work.uid))
        && control::dispatch_allowed(store, work)?)
}

fn prepared(project: &Project, key: DefinitionKey, execution: Uuid) -> anyhow::Result<bool> {
    Ok(
        WorkflowJournal::open(&project.state.planning_store, key, execution)?
            .read()?
            .iter()
            .rev()
            .find_map(|event| match event.transition {
                Transition::RuntimeQaRetryPrepared { .. } => Some(true),
                Transition::RuntimeQaReported { .. } => Some(false),
                _ => None,
            })
            .unwrap_or(false),
    )
}

fn project_retry(
    project: &Project,
    work: &Work,
    binding: &PlanningBinding,
) -> anyhow::Result<Work> {
    projection::save_integration_stage(
        &project.state.planning_store,
        &work.uid,
        binding,
        PlanningStage::RuntimeQaArtifactsReady,
        WorkStatus::InProgress,
        "Runtime QA retry prepared. Approve its new scenario request before execution.".into(),
    )
}
