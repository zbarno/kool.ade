use super::*;

pub(super) fn next(project: &mut Project) -> Option<crate::core::planning_work::Work> {
    #[cfg(target_os = "linux")]
    runtime_qa::record_progress(project);
    let controller = &mut project.activity.planning_workflow;
    if controller
        .next_tick
        .is_some_and(|time| Instant::now() < time)
    {
        return None;
    }
    controller.next_tick = Some(Instant::now() + Duration::from_millis(300));
    if controller
        .cancellation_retry
        .is_none_or(|next| Instant::now() >= next)
        && let Err(error) = control::cancellation::reconcile(project)
    {
        eprintln!(
            "Could not record workflow cancellation: {}",
            crate::error::redact_secrets(&error.to_string())
        );
        project.activity.planning_workflow.cancellation_retry =
            Some(Instant::now() + Duration::from_secs(10));
    }
    let controller = &mut project.activity.planning_workflow;
    if let Some(worker) = &controller.worker {
        let current = project
            .planning_work
            .iter()
            .find(|work| work.uid == worker.task);
        let invalidated = current.is_none_or(|work| {
            work.task_intent_archived_at_ms.is_some()
                || work.planning_workflow.as_ref() != Some(&worker.binding)
                || worker
                    .binding
                    .git_intent_revision
                    .as_ref()
                    .is_some_and(|revision| {
                        work.git_intents.get("root").map(|i| &i.approval_revision) != Some(revision)
                    })
        });
        if invalidated
            || project
                .cancelled_work
                .contains(&crate::persistence::cancelled_work::planning_id(
                    &worker.task,
                ))
        {
            worker.cancel.store(true, Ordering::Release);
        }
        if !worker.handle.as_ref().is_some_and(JoinHandle::is_finished) {
            return None;
        }
        let mut worker = controller.worker.take().unwrap();
        // Keep the handle movable while retaining cancellation on project close.
        let outcome = worker.handle.take().unwrap().join().unwrap_or_else(|_| {
            Err(anyhow::anyhow!(
                "workflow worker stopped before recording a result"
            ))
        });
        let uid = worker.task.clone();
        let cancelled = worker.cancel.load(Ordering::Acquire);
        if worker.binding.stage == PlanningStage::ImplementingTasks
            || worker.binding.stage.reconciling_specification()
            || worker.binding.stage.configuring_runtime_qa()
        {
            controller.group_checks.insert(
                worker.binding.execution,
                Instant::now() + Duration::from_secs(2),
            );
        }
        if !cancelled && outcome.as_ref().ok() != Some(&worker.binding.stage) {
            transition(project, &uid, outcome);
        }
        return None;
    }
    let recovery = project
        .planning_work
        .iter()
        .enumerate()
        .find_map(|(index, work)| {
            crate::core::executable_workflow::revisions::recovery::recover(
                &project.state.planning_store,
                work,
            )
            .transpose()
            .map(|result| (index, result))
        });
    if let Some((index, result)) = recovery {
        match result {
            Ok(updated) => {
                project.planning_work[index] = updated;
                return None;
            }
            Err(error) => {
                let work = &project.planning_work[index];
                if work.status != WorkStatus::NeedsAttention || work.detail != error.to_string() {
                    let uid = work.uid.clone();
                    transition(project, &uid, Err(error));
                    return None;
                }
            }
        }
    }
    #[cfg(target_os = "linux")]
    if !project.activity.planning_workflow.qa_retry_recovered {
        if let Err(error) = runtime_qa_retry::recover(project) {
            project
                .activity
                .pending
                .push(format!("Could not restore the Runtime QA retry: {error}"));
        }
        project.activity.planning_workflow.qa_retry_recovered = true;
    }
    let controller = &mut project.activity.planning_workflow;
    let mut failure = None;
    let selected = project
        .planning_work
        .iter()
        .find(|work| {
            work.planning_workflow.as_ref().is_some_and(|binding| {
                matches!(
                    binding.stage,
                    PlanningStage::Generating
                        | PlanningStage::PlanApproved
                        | PlanningStage::ImplementationPlanned
                        | PlanningStage::SpecificationReconciled
                        | PlanningStage::WorkspacePrepared
                        | PlanningStage::WorkValidated
                        | PlanningStage::WorkReviewed
                        | PlanningStage::ValidationRepairPending
                        | PlanningStage::WorkIntegrated
                        | PlanningStage::TasksGenerated
                        | PlanningStage::Running
                        | PlanningStage::PlanReviewReady { .. }
                ) || ((matches!(
                    binding.stage,
                    PlanningStage::ImplementingTasks
                        | PlanningStage::AwaitingAuthorRoute { .. }
                        | PlanningStage::AwaitingRepairRoute { .. }
                ) || (cfg!(target_os = "linux")
                    && (binding.stage.reconciling_specification()
                        || binding.stage.configuring_runtime_qa()
                        || matches!(
                            binding.stage,
                            PlanningStage::AwaitingPublication { .. }
                                | PlanningStage::PublicationPending { .. }
                        )
                        || binding.stage == PlanningStage::RuntimeQaArtifactsReady)))
                    && controller
                        .group_checks
                        .get(&binding.execution)
                        .is_none_or(|time| Instant::now() >= *time))
                    || (binding.stage == PlanningStage::Decomposing
                        && work.feature_uid.as_deref().is_some_and(|uid| {
                            feature::decomposition::native_batch_recorded(
                                &project.state.planning_store,
                                &project.state.workflow,
                                uid,
                            ) || project.planning_work.iter().any(|card| {
                                card.kind == crate::core::planning_work::WorkKind::TaskGeneration
                                    && card.feature_uid.as_deref() == Some(uid)
                                    && card.status == WorkStatus::Done
                            })
                        }))
                    || (matches!(binding.stage, PlanningStage::NativePlanReview { .. })
                        && controller
                            .review_revisions
                            .get(&binding.planning_run().execution)
                            != Some(&project.state.baseline_planning_revision))
                    || (matches!(
                        binding.stage,
                        PlanningStage::Review { .. } | PlanningStage::AwaitingPlanApproval { .. }
                    ) && !controller
                        .checked_reviews
                        .contains(&binding.planning_run().execution))
            }) && work.task_intent_archived_at_ms.is_none()
                && !project
                    .cancelled_work
                    .contains(&crate::persistence::cancelled_work::planning_id(&work.uid))
                && match control::dispatch_allowed(&project.state.planning_store, work) {
                    Ok(allowed) => allowed,
                    Err(error) => {
                        failure = Some((work.uid.clone(), error));
                        true
                    }
                }
        })
        .cloned();
    if let Some((uid, error)) = failure {
        transition(project, &uid, Err(error));
        return None;
    }
    selected
}
