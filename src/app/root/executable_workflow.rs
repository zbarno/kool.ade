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
mod drafts;
mod implementation;
mod projection;
mod provider;
use projection::transition;
pub(crate) use projection::{confirm, resume_after_approval};

struct Worker {
    task: String,
    binding: crate::core::executable_workflow::PlanningBinding,
    cancel: Arc<AtomicBool>,
    handle: Option<JoinHandle<anyhow::Result<PlanningStage>>>,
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
    checked_reviews: std::collections::HashSet<Uuid>,
    next_tick: Option<Instant>,
    group_checks: std::collections::HashMap<Uuid, Instant>,
}

pub(crate) fn advance(project: &mut Project, harness: &mut Option<Box<dyn AiHarness>>) {
    let controller = &mut project.activity.planning_workflow;
    if controller
        .next_tick
        .is_some_and(|time| Instant::now() < time)
    {
        return;
    }
    controller.next_tick = Some(Instant::now() + Duration::from_millis(300));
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
            return;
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
        if worker.binding.stage == PlanningStage::ImplementingTasks {
            controller.group_checks.insert(
                worker.binding.execution,
                Instant::now() + Duration::from_secs(2),
            );
        }
        if !cancelled && outcome.as_ref().ok() != Some(&worker.binding.stage) {
            transition(project, &uid, outcome);
        }
        return;
    }
    let Some(work) = project
        .planning_work
        .iter()
        .find(|work| {
            work.planning_workflow.as_ref().is_some_and(|binding| {
                matches!(
                    binding.stage,
                    PlanningStage::Generating
                        | PlanningStage::PlanApproved
                        | PlanningStage::ImplementationPlanned
                        | PlanningStage::WorkspacePrepared
                        | PlanningStage::WorkValidated
                        | PlanningStage::WorkReviewed
                        | PlanningStage::WorkIntegrated
                        | PlanningStage::TasksGenerated
                        | PlanningStage::Running
                        | PlanningStage::PlanReviewReady { .. }
                ) || (binding.stage == PlanningStage::ImplementingTasks
                    && controller
                        .group_checks
                        .get(&binding.execution)
                        .is_none_or(|time| Instant::now() >= *time))
                    || (binding.stage == PlanningStage::Decomposing
                        && work.feature_uid.is_some()
                        && project.planning_work.iter().any(|card| {
                            card.kind == crate::core::planning_work::WorkKind::TaskGeneration
                                && card.feature_uid == work.feature_uid
                                && card.status == WorkStatus::Done
                        }))
                    || (matches!(binding.stage, PlanningStage::NativePlanReview { .. })
                        && controller.review_revisions.get(&binding.execution)
                            != Some(&project.state.baseline_planning_revision))
                    || (matches!(
                        binding.stage,
                        PlanningStage::Review { .. } | PlanningStage::AwaitingPlanApproval { .. }
                    ) && !controller.checked_reviews.contains(&binding.execution))
            }) && work.task_intent_archived_at_ms.is_none()
                && !project
                    .cancelled_work
                    .contains(&crate::persistence::cancelled_work::planning_id(&work.uid))
        })
        .cloned()
    else {
        return;
    };
    let binding = work.planning_workflow.unwrap();
    let result = (|| -> anyhow::Result<Option<PlanningStage>> {
        let task_intent = Uuid::parse_str(&work.uid)?;
        let key = DefinitionKey {
            task_intent,
            phase: SourceFile::Planning,
            version: std::num::NonZeroU32::MIN,
        };
        let store = &project.state.planning_store;
        if binding.stage == PlanningStage::WorkValidated {
            let reviewer = super::configured_harness_for_project_task(
                harness,
                Some(crate::persistence::harness_settings::IMPLEMENTATION),
                &project.state.harness_routes.routes,
                &work.routing_overrides,
            );
            implementation::start_review(
                project,
                &work.uid,
                &binding,
                DefinitionKey {
                    phase: SourceFile::Implementation,
                    ..key
                },
                reviewer,
            )?;
            return Ok(None);
        }
        if matches!(
            binding.stage,
            PlanningStage::WorkspacePrepared
                | PlanningStage::ImplementationPlanned
                | PlanningStage::Decomposing
                | PlanningStage::TasksGenerated
                | PlanningStage::ImplementingTasks
                | PlanningStage::WorkReviewed
                | PlanningStage::WorkIntegrated
        ) {
            return implementation::advance(
                project,
                &work.uid,
                &binding,
                DefinitionKey {
                    phase: SourceFile::Implementation,
                    ..key
                },
            );
        }
        if let PlanningStage::PlanReviewReady { node, subject } = &binding.stage {
            projection::bind_native(project, key, &work.uid, &binding, node, subject)?;
            return Ok(Some(PlanningStage::NativePlanReview {
                node: node.clone(),
                subject: subject.clone(),
            }));
        }
        if let PlanningStage::Review { subject }
        | PlanningStage::AwaitingPlanApproval { subject, .. } = &binding.stage
        {
            use crate::core::executable_workflow::{Transition, WorkflowJournal};
            let events = WorkflowJournal::open(store, key, binding.execution)?.read()?;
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
                .insert(binding.execution);
            return Ok(recorded.then_some(PlanningStage::Running));
        }
        if matches!(
            binding.stage,
            PlanningStage::Generating | PlanningStage::PlanApproved
        ) {
            let implementation = binding.stage == PlanningStage::PlanApproved;
            let key = DefinitionKey {
                phase: if implementation {
                    SourceFile::Implementation
                } else {
                    SourceFile::Planning
                },
                ..key
            };
            if !implementation {
                match StoredDefinition::load(store, key) {
                    Ok(_) => return Ok(Some(PlanningStage::Running)),
                    Err(crate::artifacts::planning_store::StoreError::Io { source, .. })
                        if source.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => return Err(error.into()),
                }
            }
            let workspace = if let Some(intent) = work.git_intents.get("root") {
                intent.validate()?;
                anyhow::ensure!(
                    binding
                        .git_intent_revision
                        .as_ref()
                        .is_none_or(|r| *r == intent.approval_revision),
                    "workflow Git intent changed"
                );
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
                crate::core::source_workspace::bind(&project.state, &work.uid).ok_or_else(|| {
                    anyhow::anyhow!("could not bind the assigned repository revision")
                })?
            };
            let assignment = author::Assignment {
                store: store.clone(),
                repo: project.state.repo_root.clone(),
                workspace,
                template: binding.template,
                key,
                execution: binding.execution,
                goal: work.original_goal.unwrap_or(work.request),
            };
            let harness = super::configured_harness_for_project_task(
                harness,
                Some(crate::persistence::harness_settings::MANAGER),
                &project.state.harness_routes.routes,
                &work.routing_overrides,
            );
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
                    binding.execution,
                    project.state.baseline_planning_revision.clone(),
                );
            }
            let intent = work
                .git_intents
                .get("root")
                .ok_or_else(|| anyhow::anyhow!("missing approved root Git intent"))?;
            anyhow::ensure!(
                binding.git_intent_revision.as_ref() == Some(&intent.approval_revision),
                "workflow Git intent changed"
            );
            let assignment = feature::Assignment {
                store: store.clone(),
                key,
                execution: binding.execution,
                repo: project.state.repo_root.clone(),
                repositories: project.state.repositories.clone(),
                intent: intent.clone(),
            };
            let cancel = Arc::new(AtomicBool::new(false));
            let worker_cancel = cancel.clone();
            let goal = work.original_goal.unwrap_or(work.request);
            let harness = super::configured_harness_for_project_task(
                harness,
                Some(crate::persistence::harness_settings::MANAGER),
                &project.state.harness_routes.routes,
                &work.routing_overrides,
            );
            let handle = std::thread::Builder::new()
                .name("workflow-planning".into())
                .spawn(move || {
                    assignment.run(&worker_cancel, |input| {
                        drafts::generate(
                            &assignment,
                            input,
                            &goal,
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
            Ok(match discovery::advance(store, key, binding.execution)? {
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
