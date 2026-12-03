use crate::{
    app::session::Project,
    core::{
        executable_workflow::{
            DefinitionKey, PlanningStage, SourceFile, StoredDefinition, discovery,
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

struct Worker {
    task: String,
    cancel: Arc<AtomicBool>,
    handle: Option<JoinHandle<anyhow::Result<()>>>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

#[derive(Default)]
pub(crate) struct Controller {
    worker: Option<Worker>,
    checked_reviews: std::collections::HashSet<Uuid>,
    next_tick: Option<Instant>,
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
        if project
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
                "workflow author stopped before recording a result"
            ))
        });
        let uid = worker.task.clone();
        let cancelled = worker.cancel.load(Ordering::Acquire);
        if !cancelled {
            transition(project, &uid, outcome.map(|_| PlanningStage::Running));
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
                    PlanningStage::Generating | PlanningStage::Running
                ) || (matches!(binding.stage, PlanningStage::Review { .. })
                    && !controller.checked_reviews.contains(&binding.execution))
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
        if let PlanningStage::Review { subject } = &binding.stage {
            use crate::core::executable_workflow::{Transition, WorkflowJournal};
            let events = WorkflowJournal::open(store, key, binding.execution)?.read()?;
            // The receipt is durable before the board projection. A restart in
            // between those writes must never request the same approval again.
            let recorded = events.iter().any(|e| {
                matches!(&e.transition,
                Transition::ApprovalRecorded { subject: approved, .. } if approved == subject)
            });
            project
                .activity
                .planning_workflow
                .checked_reviews
                .insert(binding.execution);
            return Ok(recorded.then_some(PlanningStage::Running));
        }
        if binding.stage == PlanningStage::Generating {
            match StoredDefinition::load(store, key) {
                Ok(_) => return Ok(Some(PlanningStage::Running)),
                Err(crate::artifacts::planning_store::StoreError::Io { source, .. })
                    if source.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
            let workspace = crate::core::source_workspace::bind(&project.state, &work.uid)
                .ok_or_else(|| {
                    anyhow::anyhow!("could not bind the assigned repository revision")
                })?;
            let assignment = author::Assignment {
                store: store.clone(),
                repo: project.state.repo_root.clone(),
                workspace,
                key,
                execution: binding.execution,
                goal: work.original_goal.unwrap_or(work.request),
            };
            let harness = super::configured_harness_for_project(
                harness,
                Some(crate::persistence::harness_settings::MANAGER),
                &project.state.harness_routes.routes,
            );
            let cancel = Arc::new(AtomicBool::new(false));
            let worker_cancel = cancel.clone();
            let handle = std::thread::Builder::new()
                .name("workflow-author".into())
                .spawn(move || assignment.run(harness, worker_cancel))?;
            project.activity.planning_workflow.worker = Some(Worker {
                task: work.uid.clone(),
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

fn transition(project: &mut Project, uid: &str, result: anyhow::Result<PlanningStage>) {
    let Some(work) = project.planning_work.iter_mut().find(|w| w.uid == uid) else {
        return;
    };
    let Some(binding) = &mut work.planning_workflow else {
        return;
    };
    let (stage, status, detail) = match result {
        Ok(PlanningStage::Running) => (
            PlanningStage::Running,
            WorkStatus::InProgress,
            "Running the discovery workflow.".into(),
        ),
        Ok(stage @ PlanningStage::Review { .. }) => (
            stage,
            WorkStatus::InReview,
            "Review the discovery report in Planning workflow.".into(),
        ),
        Ok(PlanningStage::Finished) => (
            PlanningStage::Finished,
            WorkStatus::InReview,
            "Discovery workflow complete. The implementation plan still requires review.".into(),
        ),
        Err(error) => (
            PlanningStage::NeedsAttention,
            WorkStatus::NeedsAttention,
            error.to_string(),
        ),
        _ => return,
    };
    binding.stage = stage;
    work.status = status;
    work.detail = detail;
    if let Err(error) = project.save_planning_work() {
        project.activity.pending_planning_work = true;
        project
            .activity
            .pending
            .push(format!("Could not save workflow progress: {error}"));
    }
}

pub(crate) fn confirm(
    project: &mut Project,
    key: DefinitionKey,
    execution: Uuid,
    subject: &str,
) -> anyhow::Result<()> {
    let uid = key.task_intent.to_string();
    let work = project
        .planning_work
        .iter()
        .find(|work| work.uid == uid)
        .ok_or_else(|| anyhow::anyhow!("task no longer available"))?;
    anyhow::ensure!(work.task_intent_archived_at_ms.is_none() &&
        !project.cancelled_work.contains(&crate::persistence::cancelled_work::planning_id(&uid))
        && work.planning_workflow.as_ref().is_some_and(|binding|binding.execution==execution &&
            matches!(&binding.stage, PlanningStage::Review{subject:expected} if expected==subject)),
        "the displayed discovery review is no longer active");
    discovery::approve(&project.state.planning_store, key, execution, subject)?;
    transition(project, &uid, Ok(PlanningStage::Running));
    Ok(())
}

#[cfg(test)]
mod tests;
