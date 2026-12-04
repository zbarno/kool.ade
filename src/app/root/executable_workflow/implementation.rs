use super::*;
use crate::core::executable_workflow::PlanningBinding;

pub(super) fn advance(
    project: &mut Project,
    uid: &str,
    binding: &PlanningBinding,
    key: DefinitionKey,
) -> anyhow::Result<Option<PlanningStage>> {
    let store = &project.state.planning_store;
    if binding.stage == PlanningStage::TasksGenerated {
        feature::group::start(store, key, binding.execution)?;
        return Ok(Some(PlanningStage::ImplementingTasks));
    }
    if binding.stage == PlanningStage::Decomposing {
        feature::decomposition::observe(&project.state, key, binding.execution)?;
        return Ok(Some(PlanningStage::TasksGenerated));
    }
    if binding.stage == PlanningStage::WorkspacePrepared {
        let feature = feature::decomposition::start(store, key, binding.execution)?;
        crate::app::root::feature_approval::board::reconcile_task_generation_work(
            project,
            &feature,
            WorkStatus::Todo,
            "Task generation can begin once the approved specification is published.".into(),
        )
        .map_err(anyhow::Error::msg)?;
        return Ok(Some(PlanningStage::Decomposing));
    }
    let store = store.clone();
    let root = project.state.repo_root.clone();
    let cancel = Arc::new(AtomicBool::new(false));
    let worker_cancel = cancel.clone();
    let execution = binding.execution;
    let preparing_qa = binding.stage == PlanningStage::WorkReviewed;
    let validating = binding.stage == PlanningStage::WorkIntegrated;
    let integrating = binding.stage == PlanningStage::ImplementingTasks;
    let handle = std::thread::Builder::new()
        .name("workflow-workspace".into())
        .spawn(move || {
            if preparing_qa {
                feature::qa::prepare(&store, &root, key, execution, worker_cancel)?;
                return Ok(PlanningStage::AwaitingRuntimeQa);
            }
            if validating {
                return Ok(
                    if feature::validation::run(&store, &root, key, execution, worker_cancel)? {
                        PlanningStage::WorkValidated
                    } else {
                        PlanningStage::ValidationFailed
                    },
                );
            }
            if integrating {
                return Ok(
                    if feature::group::integrate(&store, &root, key, execution, worker_cancel)? {
                        PlanningStage::WorkIntegrated
                    } else {
                        PlanningStage::ImplementingTasks
                    },
                );
            }
            feature::prepare_workspace(&store, &root, key, execution, worker_cancel)?;
            Ok(PlanningStage::WorkspacePrepared)
        })?;
    project.activity.planning_workflow.worker = Some(Worker {
        task: uid.to_owned(),
        binding: binding.clone(),
        cancel,
        handle: Some(handle),
    });
    Ok(None)
}

pub(super) fn start_review(
    project: &mut Project,
    uid: &str,
    binding: &PlanningBinding,
    key: DefinitionKey,
    harness: Box<dyn AiHarness>,
) -> anyhow::Result<()> {
    let store = project.state.planning_store.clone();
    let root = project.state.repo_root.clone();
    let cancel = Arc::new(AtomicBool::new(false));
    let worker_cancel = cancel.clone();
    let execution = binding.execution;
    let handle = std::thread::Builder::new()
        .name("workflow-code-review".into())
        .spawn(move || {
            Ok(
                if feature::review::run(
                    &store,
                    &root,
                    key,
                    execution,
                    worker_cancel,
                    harness.as_ref(),
                )? {
                    PlanningStage::WorkReviewed
                } else {
                    PlanningStage::ReviewFindings
                },
            )
        })?;
    project.activity.planning_workflow.worker = Some(Worker {
        task: uid.to_owned(),
        binding: binding.clone(),
        cancel,
        handle: Some(handle),
    });
    Ok(())
}
