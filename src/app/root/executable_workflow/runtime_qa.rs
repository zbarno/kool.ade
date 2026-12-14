use super::*;
use crate::{
    app::root::tick::activity::runtime_qa::recipe_queue::{progress, workflow},
    core::executable_workflow::{PlanningBinding, Transition, WorkflowJournal},
    harness::LiveProgress,
    project_runtime::ProjectRuntimeStore,
};
use std::sync::mpsc::{self, Receiver};

pub(super) struct Progress {
    ticket: String,
    updates: Receiver<LiveProgress>,
}

pub(super) fn worker_matches(
    project: &Project,
    task: uuid::Uuid,
    execution: uuid::Uuid,
    run_id: &str,
) -> bool {
    let controller = &project.activity.planning_workflow;
    controller.worker.as_ref().is_some_and(|worker| {
        worker.task == task.to_string()
            && worker.binding.execution == execution
            && controller
                .recipe_progress
                .as_ref()
                .is_some_and(|progress| progress.ticket == format!("workflow-run/{task}/{run_id}"))
    })
}

pub(super) fn record_progress(project: &mut Project) {
    if let Some(progress) = project.activity.planning_workflow.recipe_progress.take() {
        loop {
            match progress.updates.try_recv() {
                Ok(update) => progress::record(project, &progress.ticket, update),
                Err(mpsc::TryRecvError::Disconnected) => return,
                Err(mpsc::TryRecvError::Empty) => break,
            }
        }
        project.activity.planning_workflow.recipe_progress = Some(progress);
    }
}

pub(super) fn start(
    project: &mut Project,
    uid: &str,
    binding: &PlanningBinding,
    key: DefinitionKey,
) -> anyhow::Result<Option<PlanningStage>> {
    let execution = binding.execution;
    project
        .activity
        .planning_workflow
        .group_checks
        .insert(execution, Instant::now() + Duration::from_secs(2));
    let store = &project.state.planning_store;
    let digest = WorkflowJournal::open(store, key, execution)?
        .read()?
        .into_iter()
        .rev()
        .find_map(|e| match e.transition {
            Transition::RuntimeQaAssigned { digest, .. } => Some(digest),
            _ => None,
        })
        .ok_or_else(|| anyhow::anyhow!("Runtime QA assignment is missing"))?;
    let assignment = feature::qa::load_current(store, key, execution, &digest)?;
    let scoped = assignment.runtime_store(store, key)?;
    let manifest = ProjectRuntimeStore::new(&scoped)
        .load_manifest()?
        .ok_or_else(|| anyhow::anyhow!("Runtime QA manifest is missing"))?;
    if matches!(binding.stage, PlanningStage::RuntimeQaRecipeAttention{revision,..} if revision == manifest.revision)
    {
        return Ok(None);
    }
    let Some(target) = manifest.candidate_targets.iter().find(|target| {
        manifest.is_active_target(uid, &target.target_id)
            && (target.build_recipe_ref.is_some() || !target.test_recipe_refs.is_empty())
    }) else {
        return Ok(None);
    };
    let ticket = format!("workflow-qa/{uid}/{execution}/{digest}");
    let cache_refs =
        match crate::app::root::runtime_dependencies::prepared_dependency_cache_refs_for_ticket(
            project,
            &ticket,
            &target.required_dependencies,
        ) {
            Ok(refs) => refs,
            Err(reason) => {
                return Ok(Some(PlanningStage::RuntimeQaRecipeAttention {
                    revision: manifest.revision,
                    reason,
                }));
            }
        };
    let (progress, updates) = mpsc::channel();
    let work = workflow::Work {
        key,
        execution,
        assignment: digest,
        cache_refs,
        progress,
    };
    let store = store.clone();
    let root = project.state.repo_root.clone();
    let cancel = Arc::new(AtomicBool::new(false));
    let worker_cancel = cancel.clone();
    let handle = std::thread::Builder::new()
        .name("workflow-runtime-recipes".into())
        .spawn(move || workflow::advance(&store, &root, work, worker_cancel))?;
    let controller = &mut project.activity.planning_workflow;
    controller.recipe_progress = Some(Progress { ticket, updates });
    controller.worker = Some(Worker {
        task: uid.to_owned(),
        binding: binding.clone(),
        cancel,
        handle: Some(handle),
    });
    Ok(None)
}

pub(super) fn dispatch(
    project: &mut Project,
    uid: &str,
    binding: &PlanningBinding,
    harness: &mut Option<Box<dyn AiHarness>>,
) -> anyhow::Result<Option<PlanningStage>> {
    use crate::app::root::tick::activity::runtime_qa::workflow_dispatch::{self, Dispatch};
    project
        .activity
        .planning_workflow
        .group_checks
        .insert(binding.execution, Instant::now() + Duration::from_secs(2));
    let worker = match workflow_dispatch::advance(
        project,
        Uuid::parse_str(uid)?,
        binding.execution,
        harness,
    )? {
        Dispatch::Waiting => return Ok(None),
        Dispatch::ReportReady(outcome) => {
            return Ok(Some(PlanningStage::RuntimeQaReported { outcome }));
        }
        Dispatch::Started(worker) => worker,
    };
    let workspace = project.state.planning_store.project_id;
    let ticket = format!("workflow-run/{uid}/{}", worker.qa_run_id);
    let cancel = Arc::new(AtomicBool::new(false));
    let worker_cancel = cancel.clone();
    let (sender, updates) = mpsc::channel();
    let handle = std::thread::Builder::new()
        .name("workflow-runtime-qa".into())
        .spawn(move || {
            loop {
                if worker_cancel.load(Ordering::Acquire) {
                    worker.cancel();
                }
                while let Some(update) = worker.take_progress() {
                    let _ = sender.send(update);
                }
                match worker.take_result() {
                    Ok(Some(result)) => {
                        // The next tick applies the independently persisted report under the run lock.
                        if let Err(error) = result {
                            let root = crate::runtime_qa::RuntimeQaStore::local_root_for_workspace(
                                workspace,
                            )
                            .map_err(anyhow::Error::msg)?;
                            if crate::runtime_qa::RuntimeQaStore::new(root)
                                .load_current_run(&worker.qa_run_id)
                                .is_err()
                            {
                                anyhow::bail!(
                                    "Runtime QA stopped before recording a report: {error}"
                                );
                            }
                        }
                        break Ok(PlanningStage::RuntimeQaArtifactsReady);
                    }
                    Err(()) => anyhow::bail!("Runtime QA worker stopped without a result"),
                    Ok(None) => std::thread::sleep(Duration::from_millis(100)),
                }
            }
        })?;
    let controller = &mut project.activity.planning_workflow;
    controller.recipe_progress = Some(Progress { ticket, updates });
    controller.worker = Some(Worker {
        task: uid.into(),
        binding: binding.clone(),
        cancel,
        handle: Some(handle),
    });
    Ok(None)
}
