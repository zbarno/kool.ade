//! Project the board's durable cancellation into each active phase journal.
//! The board record fences scheduling even if a competing observation wins
//! the next journal slot. Another scheduler pass can then record cancellation.
use super::*;

pub(in crate::app::root) fn reconcile(project: &mut Project) -> anyhow::Result<()> {
    let controller = &mut project.activity.planning_workflow;
    let mut failure = None;
    for work in &project.planning_work {
        let Some(binding) = &work.planning_workflow else {
            continue;
        };
        if !project
            .cancelled_work
            .contains(&crate::persistence::cancelled_work::planning_id(&work.uid))
            || controller
                .recorded_cancellations
                .contains(&binding.execution)
        {
            continue;
        }
        let worker = controller.worker.as_ref().filter(|w| w.task == work.uid);
        if let Some(worker) = worker {
            worker.cancel.store(true, Ordering::Release);
        }
        match record(&project.state.planning_store, work) {
            Ok(()) if worker.is_none() => {
                controller.recorded_cancellations.insert(binding.execution);
            }
            Ok(()) => {}
            Err(error) => {
                failure = Some(error);
            }
        }
    }
    match failure {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

fn record(store: &PlanningStore, work: &Work) -> anyhow::Result<()> {
    let task_intent = Uuid::parse_str(&work.uid)?;
    let binding = work
        .planning_workflow
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("Workflow unavailable"))?;
    for phase in [SourceFile::Planning, SourceFile::Implementation] {
        let (key, execution) = binding.phase_run(task_intent, phase);
        let journal = match WorkflowJournal::open(store, key, execution) {
            Ok(journal) => journal,
            Err(crate::artifacts::planning_store::StoreError::Io { source, .. })
                if source.kind() == std::io::ErrorKind::NotFound =>
            {
                continue;
            }
            Err(error) => return Err(error.into()),
        };
        let events = journal.read()?;
        let Some(last) = events.last() else { continue };
        if events.iter().any(|e| {
            matches!(
                e.transition,
                Transition::Completed
                    | Transition::Cancelled { .. }
                    | Transition::Superseded { .. }
            )
        }) {
            continue;
        }
        journal.append(ObservedEvent {
            sequence: last.sequence + 1,
            transition: Transition::Cancelled { generation: 1 },
            observed_at: chrono::Utc::now(),
            ..last.clone()
        })?;
    }
    Ok(())
}
