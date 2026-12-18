//! Append observations to the exact saved workflow attempt after reconnect.
use super::*;

mod settlement;
pub(crate) use settlement::resolve_remote_failure;

pub(crate) fn observe_remote_recovery(
    store: &PlanningStore,
    scope: &crate::persistence::telemetry::record::WorkflowChild,
    remote_execution: Uuid,
    state: Option<crate::execution::contract::ExecutionLifecycleV1>,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        scope.project == store.project_id,
        "Recovery belongs to another project"
    );
    let _lock = lock_children(store, scope.definition, scope.execution)?;
    let definition = StoredDefinition::load(store, scope.definition)?;
    let journal = WorkflowJournal::open(store, scope.definition, scope.execution)?;
    let events = journal.read()?;
    let view = ExecutionView::replay(&definition.graph, scope.execution, &events)
        .map_err(anyhow::Error::msg)?;
    if view
        .child_attempts
        .get(&(scope.group.clone(), scope.child))
        .is_some_and(|child| {
            child.attempt == scope.attempt
                && matches!(
                    &child.state,
                    crate::core::executable_workflow::ChildState::RemoteRecovery {
                        execution,
                        observed,
                    } if *execution == remote_execution && (state.is_none() || state == *observed)
                )
        })
    {
        return Ok(());
    }
    if view
        .child_attempts
        .get(&(scope.group.clone(), scope.child))
        .is_some_and(|child| {
            child.attempt == scope.attempt
                && matches!(
                    &child.state,
                    crate::core::executable_workflow::ChildState::RetryReady {
                        execution,
                        observed,
                        ..
                    } if *execution == remote_execution && state == Some(*observed)
                )
        })
    {
        return Ok(());
    }
    journal.append(ObservedEvent {
        schema_version: 1,
        execution: scope.execution,
        graph_digest: definition.graph.digest().into(),
        sequence: events.len() as u64 + 1,
        observed_at: chrono::Utc::now(),
        transition: Transition::ChildRemoteRecoveryObserved {
            node: scope.group.clone(),
            task: scope.child,
            attempt: scope.attempt,
            remote_execution,
            state,
        },
    })?;
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests;
