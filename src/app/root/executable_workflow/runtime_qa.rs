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
