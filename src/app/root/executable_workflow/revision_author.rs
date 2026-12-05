//! Launch the configured Man.ager for an explicitly requested workflow revision.
use super::*;
use crate::{
    core::executable_workflow::revisions::{generation::RevisionCheckpoint, versions},
    execution::contract::WorkspaceRef,
};
use std::num::NonZeroU32;

pub(in crate::app::root) fn request(
    project: &mut Project,
    harness: &mut Option<Box<dyn AiHarness>>,
    key: DefinitionKey,
    execution: Uuid,
    reason: &str,
) -> anyhow::Result<()> {
    let reason = reason.trim();
    anyhow::ensure!(
        !reason.is_empty() && reason.len() <= 4096,
        "Describe the change this workflow needs in 4,096 bytes or fewer."
    );
    anyhow::ensure!(
        project.activity.planning_workflow.worker.is_none(),
        "Wait for the current workflow operation to settle."
    );
    let store = &project.state.planning_store;
    let work = crate::core::planning_work::load_one(store, key.task_intent)?;
    let binding = work
        .planning_workflow
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("Workflow is unavailable."))?
        .clone();
    let checkpoint = RevisionCheckpoint::capture(store, key, execution, reason)?;
    let input = checkpoint.current_inputs(store)?;
    let latest = versions(store, key)?.last().copied().unwrap_or(key.version);
    let version = latest
        .get()
        .checked_add(1)
        .and_then(NonZeroU32::new)
        .ok_or_else(|| anyhow::anyhow!("This workflow has no available version numbers."))?;
    let replacement = DefinitionKey { version, ..key };
    let replacement_execution = Uuid::new_v4();
    let assignment = author::Assignment {
        store: store.clone(),
        repo: project.state.repo_root.clone(),
        workspace: WorkspaceRef {
            project_id: store.project_id.to_string(),
            task_id: work.uid.clone(),
            source_sha: input.git_intent.source_sha.clone(),
        },
        key: replacement,
        execution: replacement_execution,
        goal: format!(
            "{}\n\n{}\n\nOperator's revision request: {}",
            work.original_goal.as_deref().unwrap_or(&work.request),
            checkpoint.summary(),
            reason,
        ),
        template: binding.template,
    };
    let harness = super::super::configured_harness_for_project_task(
        harness,
        Some(crate::persistence::harness_settings::MANAGER),
        &project.state.harness_routes.routes,
        &work.routing_overrides,
    );
    let cancel = Arc::new(AtomicBool::new(false));
    let worker_cancel = Arc::clone(&cancel);
    let store = store.clone();
    let stage = binding.stage.clone();
    let handle = std::thread::Builder::new()
        .name("workflow-revision-author".into())
        .spawn(move || {
            let repo = assignment.repo.clone();
            assignment.run_author(harness, Arc::clone(&worker_cancel), Some(&checkpoint))?;
            anyhow::ensure!(
                !worker_cancel.load(Ordering::Acquire),
                "workflow revision generation cancelled"
            );
            checkpoint.save_proposal(&store, &repo, replacement, replacement_execution, &input)?;
            Ok(stage)
        })?;
    let controller = &mut project.activity.planning_workflow;
    controller.worker = Some(Worker {
        task: work.uid,
        binding,
        cancel,
        handle: Some(handle),
    });
    controller.next_tick = None;
    Ok(())
}
