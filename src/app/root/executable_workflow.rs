use crate::{
    app::session::Project,
    core::{
        executable_workflow::{
            DefinitionKey, PlanningStage, PlanningTemplate, SourceFile, StoredDefinition,
            discovery, feature,
        },
        planning_work::WorkStatus,
    },
    harness::AiHarness,
};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};
use uuid::Uuid;

mod author;
pub(super) mod control;
mod drafts;
mod implementation;
mod projection;
pub(in crate::app::root) mod provider;
#[cfg(target_os = "linux")]
mod publication;
pub(in crate::app::root) mod revision_author;
#[cfg(target_os = "linux")]
mod runtime_qa;
#[cfg(target_os = "linux")]
pub(in crate::app::root) mod runtime_qa_retry;
mod scheduling;
use projection::transition;
pub(crate) use projection::{confirm, resume_after_approval};

struct Worker {
    task: String,
    binding: crate::core::executable_workflow::PlanningBinding,
    cancel: Arc<AtomicBool>,
    handle: Option<JoinHandle<anyhow::Result<PlanningStage>>>,
}

#[cfg(target_os = "linux")]
pub(super) fn runtime_qa_worker_matches(
    project: &Project,
    task: Uuid,
    execution: Uuid,
    run_id: &str,
) -> bool {
    runtime_qa::worker_matches(project, task, execution, run_id)
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

#[derive(Default)]
pub(crate) struct Controller {
    worker: Option<Worker>,
    review_revisions: std::collections::HashMap<Uuid, String>,
    recorded_cancellations: std::collections::HashSet<Uuid>,
    cancellation_retry: Option<Instant>,
    #[cfg(target_os = "linux")]
    qa_retry_recovered: bool,
    checked_reviews: std::collections::HashSet<Uuid>,
    #[cfg(target_os = "linux")]
    recipe_progress: Option<runtime_qa::Progress>,
    next_tick: Option<Instant>,
    group_checks: std::collections::HashMap<Uuid, Instant>,
}

pub(super) fn approve_revision(
    project: &mut Project,
    key: DefinitionKey,
    execution: Uuid,
    subject: &str,
) -> anyhow::Result<()> {
    let controller = &mut project.activity.planning_workflow;
    anyhow::ensure!(
        controller
            .worker
            .as_ref()
            .is_none_or(|worker| worker.binding.execution != execution),
        "Wait for the in-flight workflow operation to settle."
    );
    let saved = crate::core::executable_workflow::revisions::approve(
        &project.state.planning_store,
        &project.state.repo_root,
        key,
        execution,
        subject,
    )?;
    if let Some(work) = project
        .planning_work
        .iter_mut()
        .find(|work| work.uid == saved.uid)
    {
        *work = saved;
    } else {
        project.planning_work.push(saved);
    }
    controller.next_tick = None;
    Ok(())
}

pub(super) fn request_replan(
    project: &mut Project,
    key: DefinitionKey,
    execution: Uuid,
    reason: &str,
) -> anyhow::Result<()> {
    request_replan_with_intent(project, key, execution, reason, None)
}

pub(super) fn request_replan_with_intent(
    project: &mut Project,
    key: DefinitionKey,
    execution: Uuid,
    reason: &str,
    intent: Option<crate::core::git_intent::GitIntentV1>,
) -> anyhow::Result<()> {
    change_replan(project, |store| {
        crate::core::executable_workflow::revisions::replan::start(
            store, key, execution, reason, intent,
        )
    })
}

pub(super) fn discard_replan(
    project: &mut Project,
    key: DefinitionKey,
    execution: Uuid,
) -> anyhow::Result<()> {
    change_replan(project, |store| {
        crate::core::executable_workflow::revisions::replan::discard(store, key, execution)
    })
}

fn change_replan(
    project: &mut Project,
    change: impl FnOnce(
        &crate::artifacts::planning_store::PlanningStore,
    ) -> anyhow::Result<crate::core::planning_work::Work>,
) -> anyhow::Result<()> {
    let controller = &mut project.activity.planning_workflow;
    anyhow::ensure!(
        controller.worker.is_none(),
        "Wait for the current workflow operation to settle."
    );
    let store = &project.state.planning_store;
    let work = change(store)?;
    if let Some(current) = project
        .planning_work
        .iter_mut()
        .find(|item| item.uid == work.uid)
    {
        *current = work;
    } else {
        project.planning_work.push(work);
    }
    project.state.baseline_planning_revision = store.revision()?;
    controller.next_tick = None;
    Ok(())
}

pub(crate) fn advance(project: &mut Project, harness: &mut Option<Box<dyn AiHarness>>) {
    let Some(work) = scheduling::next(project) else {
        return;
    };
    let binding = work.planning_workflow.as_ref().unwrap();
    let original_goal = work.original_goal.as_deref().unwrap_or(&work.request);
    let result = (|| -> anyhow::Result<Option<PlanningStage>> {
        let task_intent = Uuid::parse_str(&work.uid)?;
        let (key, planning_execution) = binding.phase_run(task_intent, SourceFile::Planning);
        let (implementation_key, _) = binding.phase_run(task_intent, SourceFile::Implementation);
        let store = &project.state.planning_store;
        #[cfg(target_os = "linux")]
        if let PlanningStage::AwaitingPublication { subject }
        | PlanningStage::PublicationPending { subject, .. } = &binding.stage
        {
            return publication::start(project, &work.uid, binding, implementation_key, subject);
        }
        #[cfg(target_os = "linux")]
        if binding.stage.reconciling_specification()
            || binding.stage == PlanningStage::SpecificationReconciled
        {
            return implementation::start_after_qa(
                project,
                &work.uid,
                binding,
                implementation_key,
                harness,
            );
        }
        #[cfg(target_os = "linux")]
        if binding.stage == PlanningStage::RuntimeQaArtifactsReady {
            return runtime_qa::dispatch(project, &work.uid, binding, harness);
        }
        #[cfg(target_os = "linux")]
        if binding.stage.configuring_runtime_qa() {
            return runtime_qa::start(project, &work.uid, binding, implementation_key);
        }
        if matches!(
            binding.stage,
            PlanningStage::WorkspacePrepared
                | PlanningStage::ImplementationPlanned
                | PlanningStage::Decomposing
                | PlanningStage::TasksGenerated
                | PlanningStage::ImplementingTasks
                | PlanningStage::WorkReviewed
                | PlanningStage::WorkValidated
                | PlanningStage::WorkIntegrated
                | PlanningStage::ValidationRepairPending
                | PlanningStage::AwaitingRepairRoute { .. }
        ) {
            return implementation::advance(
                project,
                &work.uid,
                &work.routing_overrides,
                binding,
                implementation_key,
                harness,
            );
        }
        if let PlanningStage::PlanReviewReady { node, subject } = &binding.stage {
            projection::bind_native(project, key, &work.uid, binding, node, subject)?;
            return Ok(Some(PlanningStage::NativePlanReview {
                node: node.clone(),
                subject: subject.clone(),
            }));
        }
        if let PlanningStage::Review { subject }
        | PlanningStage::AwaitingPlanApproval { subject, .. } = &binding.stage
        {
            use crate::core::executable_workflow::{Transition, WorkflowJournal};
            StoredDefinition::load_for_execution(store, key)?;
            let events = WorkflowJournal::open(store, key, planning_execution)?.read()?;
            // The receipt is durable before the board projection. A restart in
            // between those writes must never request the same approval again.
            let recorded = events.iter().any(|e| {
                matches!(&e.transition,
                Transition::ApprovalRecorded { subject: approved, .. } | Transition::PlanApprovalRecorded { subject: approved, .. } if approved == subject)
            });
            project
                .activity
                .planning_workflow
                .checked_reviews
                .insert(planning_execution);
            return Ok(recorded.then_some(PlanningStage::Running));
        }
        if let Some(phase) = match &binding.stage {
            PlanningStage::Generating => Some(SourceFile::Planning),
            PlanningStage::PlanApproved => Some(SourceFile::Implementation),
            PlanningStage::AwaitingAuthorRoute { phase, .. } => Some(*phase),
            _ => None,
        } {
            let implementation = phase == SourceFile::Implementation;
            let (key, execution) = binding.phase_run(task_intent, phase);
            if !implementation {
                match StoredDefinition::load_for_execution(store, key) {
                    Ok(_) => return Ok(Some(PlanningStage::Running)),
                    Err(crate::artifacts::planning_store::StoreError::Io { source, .. })
                        if source.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => return Err(error.into()),
                }
            }
            let workspace =
                if let Some(intent) = feature::planning_git_intent(store, &work, binding)? {
                    crate::execution::contract::WorkspaceRef {
                        project_id: store.project_id.to_string(),
                        task_id: work.uid.clone(),
                        source_sha: intent.source_sha.clone(),
                    }
                } else {
                    anyhow::ensure!(
                        binding.template == PlanningTemplate::Discovery,
                        "Feature planning requires approved Git intent"
                    );
                    crate::core::source_workspace::bind(&project.state, &work.uid).ok_or_else(
                        || anyhow::anyhow!("could not bind the assigned repository revision"),
                    )?
                };
            let assignment = author::Assignment {
                store: store.clone(),
                repo: project.state.repo_root.clone(),
                workspace,
                template: binding.template,
                key,
                execution,
                goal: if implementation {
                    original_goal.to_owned()
                } else {
                    crate::core::executable_workflow::revisions::replan::planning_goal(
                        store,
                        task_intent,
                        binding,
                        original_goal.to_owned(),
                    )?
                },
            };
            let harness = super::configured_harness_for_project_task(
                harness,
                Some(crate::persistence::harness_settings::MANAGER),
                &project.state.harness_routes.routes,
                &work.routing_overrides,
            );
            if let Some(reason) = harness.route_blocker() {
                project
                    .activity
                    .planning_workflow
                    .group_checks
                    .insert(binding.execution, Instant::now() + Duration::from_secs(2));
                return Ok(Some(PlanningStage::AwaitingAuthorRoute { phase, reason }));
            }
            let cancel = Arc::new(AtomicBool::new(false));
            let worker_cancel = cancel.clone();
            let handle = std::thread::Builder::new()
                .name("workflow-author".into())
                .spawn(move || {
                    assignment.run(harness, worker_cancel).map(|_| {
                        if implementation {
                            PlanningStage::ImplementationPlanned
                        } else {
                            PlanningStage::Running
                        }
                    })
                })?;
            project.activity.planning_workflow.worker = Some(Worker {
                task: work.uid.clone(),
                binding: binding.clone(),
                cancel,
                handle: Some(handle),
            });
            Ok(None)
        } else if binding.template == PlanningTemplate::Feature {
            if matches!(binding.stage, PlanningStage::NativePlanReview { .. }) {
                project.activity.planning_workflow.review_revisions.insert(
                    planning_execution,
                    project.state.baseline_planning_revision.clone(),
                );
            }
            anyhow::ensure!(
                binding.git_intent_revision.is_some(),
                "missing approved root Git intent"
            );
            let intent = feature::planning_git_intent(store, &work, binding)?
                .ok_or_else(|| anyhow::anyhow!("missing approved root Git intent"))?;
            let assignment = feature::Assignment {
                store: store.clone(),
                key,
                execution: planning_execution,
                repo: project.state.repo_root.clone(),
                repositories: project.state.repositories.clone(),
                intent: intent.clone(),
            };
            let cancel = Arc::new(AtomicBool::new(false));
            let worker_cancel = cancel.clone();
            let goal = crate::core::executable_workflow::revisions::replan::planning_goal(
                store,
                task_intent,
                binding,
                original_goal.to_owned(),
            )?;
            let harness = super::configured_harness_for_project_task(
                harness,
                Some(crate::persistence::harness_settings::MANAGER),
                &project.state.harness_routes.routes,
                &work.routing_overrides,
            );
            let issue_source = work.github_issue_source.clone();
            let handle = std::thread::Builder::new()
                .name("workflow-planning".into())
                .spawn(move || {
                    assignment.run(&worker_cancel, |input| {
                        drafts::generate(
                            &assignment,
                            input,
                            &goal,
                            issue_source.as_ref(),
                            &worker_cancel,
                            harness.as_ref(),
                        )
                    })
                })?;
            project.activity.planning_workflow.worker = Some(Worker {
                task: work.uid.clone(),
                binding: binding.clone(),
                cancel,
                handle: Some(handle),
            });
            Ok(None)
        } else {
            Ok(match discovery::advance(store, key, planning_execution)? {
                discovery::DiscoveryProgress::Advanced => None,
                discovery::DiscoveryProgress::AwaitingReview { subject } => {
                    Some(PlanningStage::Review { subject })
                }
                discovery::DiscoveryProgress::Completed => Some(PlanningStage::Finished),
            })
        }
    })();
    match result {
        Ok(None) => {}
        Ok(Some(stage)) => transition(project, &work.uid, Ok(stage)),
        Err(error) => transition(project, &work.uid, Err(error)),
    }
}

#[cfg(test)]
mod tests;
