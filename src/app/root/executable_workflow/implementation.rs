use super::*;
use crate::core::executable_workflow::PlanningBinding;

pub(super) fn advance(
    project: &mut Project,
    uid: &str,
    task_routes: &std::collections::BTreeMap<
        String,
        crate::persistence::harness_settings::WorkRoute,
    >,
    binding: &PlanningBinding,
    key: DefinitionKey,
    harness: &mut Option<Box<dyn AiHarness>>,
) -> anyhow::Result<Option<PlanningStage>> {
    let mut configured = || {
        super::super::configured_harness_for_project_task(
            harness,
            Some(crate::persistence::harness_settings::IMPLEMENTATION),
            &project.state.harness_routes.routes,
            task_routes,
        )
    };
    if binding.stage == PlanningStage::WorkValidated {
        let reviewer = configured();
        start_review(project, uid, binding, key, reviewer)?;
        return Ok(None);
    }
    let repair_harness = matches!(
        binding.stage,
        PlanningStage::ValidationRepairPending | PlanningStage::AwaitingRepairRoute { .. }
    )
    .then(configured);
    if let Some(reason) = repair_harness.as_ref().and_then(|h| h.route_blocker()) {
        project
            .activity
            .planning_workflow
            .group_checks
            .insert(binding.execution, Instant::now() + Duration::from_secs(2));
        return Ok(Some(PlanningStage::AwaitingRepairRoute { reason }));
    }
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
        let (feature, accepted) = feature::decomposition::start(store, key, binding.execution)?;
        let (status, detail) = if accepted {
            (WorkStatus::Done, "The approved task batch is recorded.")
        } else {
            (
                WorkStatus::Todo,
                "Task generation can begin once the approved specification is published.",
            )
        };
        crate::app::root::feature_approval::board::reconcile_task_generation_work(
            project,
            &feature,
            status,
            detail.into(),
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
            if let Some(harness) = repair_harness {
                feature::validation::repair_failed_integration(
                    &store,
                    &root,
                    key,
                    execution,
                    worker_cancel,
                    harness.as_ref(),
                )?;
                return Ok(PlanningStage::WorkIntegrated);
            }
            if validating {
                return Ok(
                    if feature::validation::run(&store, &root, key, execution, worker_cancel)? {
                        PlanningStage::WorkValidated
                    } else if feature::validation::has_repair_request(&store, key, execution)? {
                        PlanningStage::ValidationRepairPending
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

pub(super) fn start_after_qa(
    project: &mut Project,
    uid: &str,
    binding: &PlanningBinding,
    key: DefinitionKey,
    harness: &mut Option<Box<dyn AiHarness>>,
) -> anyhow::Result<Option<PlanningStage>> {
    let store = project.state.planning_store.clone();
    let execution = binding.execution;
    project
        .activity
        .planning_workflow
        .group_checks
        .insert(execution, Instant::now() + Duration::from_secs(2));
    let work = crate::core::planning_work::load_one(&store, key.task_intent)?;
    if matches!(
        binding.stage,
        PlanningStage::RuntimeQaReported { .. } | PlanningStage::AwaitingChildCompletion { .. }
    ) {
        // Each native child may append a specification revision on completion.
        // Reconcile the aggregate only after those revisions are durable.
        let feature = work
            .feature_uid
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("workflow Feature is missing"))?;
        let lifecycle = crate::core::lifecycle::LifecycleStore::new(&store);
        let tasks = lifecycle.load_feature(feature)?.task_uids;
        anyhow::ensure!(!tasks.is_empty(), "workflow Feature has no generated tasks");
        let mut remaining = 0;
        for uid in tasks {
            if lifecycle.load_task(&uid)?.phase != crate::core::lifecycle::TaskPhase::Done {
                remaining += 1;
            }
        }
        if remaining > 0 {
            let waiting = PlanningStage::AwaitingChildCompletion { remaining };
            return Ok((binding.stage != waiting).then_some(waiting));
        }
    }
    if let PlanningStage::SpecificationFindings { sequence } = binding.stage {
        let feature = work
            .feature_uid
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("workflow Feature is missing"))?;
        if crate::core::lifecycle::LifecycleStore::new(&store)
            .load_spec_revision(feature)?
            .is_some_and(|r| r.seq == sequence)
        {
            return Ok(None);
        }
    }
    let preparing_pr = binding.stage == PlanningStage::SpecificationReconciled;
    let (name, route) = if preparing_pr {
        (
            "workflow-publication-preparation",
            crate::persistence::harness_settings::IMPLEMENTATION,
        )
    } else {
        (
            "workflow-spec-reconciliation",
            crate::persistence::harness_settings::PLAN_REVIEW,
        )
    };
    let provider = crate::app::root::configured_harness_for_project_task(
        harness,
        Some(route),
        &project.state.harness_routes.routes,
        &work.routing_overrides,
    );
    let code = project.state.repo_root.clone();
    let cancel = Arc::new(AtomicBool::new(false));
    let worker_cancel = cancel.clone();
    let handle = std::thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            if preparing_pr {
                feature::publication::prepare(
                    &store,
                    &code,
                    key,
                    execution,
                    worker_cancel,
                    provider.as_ref(),
                )
            } else {
                crate::app::root::spec_reconciliation::workflow::run(
                    &store,
                    &code,
                    key,
                    execution,
                    worker_cancel,
                    provider.as_ref(),
                )
            }
        })?;
    project.activity.planning_workflow.worker = Some(Worker {
        task: uid.into(),
        binding: binding.clone(),
        cancel,
        handle: Some(handle),
    });
    Ok(None)
}
