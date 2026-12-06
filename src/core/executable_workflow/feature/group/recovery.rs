//! Append observations to the exact saved workflow attempt after reconnect.
use super::*;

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
                    child.state,
                    crate::core::executable_workflow::ChildState::RemoteRecovery {
                        execution,
                        observed,
                    } if execution == remote_execution && (state.is_none() || state == observed)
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
mod tests {
    use super::*;
    use crate::{
        artifacts::planning_store::StoreMode, core::executable_workflow::ChildState,
        execution::contract::ExecutionLifecycleV1, persistence::telemetry::record::WorkflowChild,
    };
    use std::num::NonZeroU32;

    /// Covers the saved child attempt, append deduplication and restart replay.
    /// In-memory state alone cannot verify that the prior journal bytes survived.
    /// Uses a disposable planning store without an SSH worker or provider.
    #[test]
    fn unresolved_child_recovery_survives_reopen_and_fences_duplicate_dispatch() {
        let temporary = tempfile::tempdir().unwrap();
        let store = PlanningStore::new(Uuid::new_v4(), temporary.path(), StoreMode::ManagedLocal);
        let key = DefinitionKey {
            task_intent: Uuid::new_v4(),
            phase: SourceFile::Implementation,
            version: NonZeroU32::MIN,
        };
        StoredDefinition::create(
            &store,
            key,
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/fixtures/executable-workflow/feature-implementation.py"
            )),
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/fixtures/executable-workflow/feature-implementation.json"
            )),
        )
        .unwrap();
        let definition = StoredDefinition::load(&store, key).unwrap();
        let scope = WorkflowChild {
            project: store.project_id,
            definition: key,
            execution: Uuid::new_v4(),
            group: "implement_children".into(),
            child: Uuid::new_v4(),
            attempt: Uuid::new_v4(),
        };
        let observation = |sequence, transition| ObservedEvent {
            schema_version: 1,
            execution: scope.execution,
            graph_digest: definition.graph.digest().into(),
            sequence,
            observed_at: chrono::Utc::now(),
            transition,
        };
        let digest = "a".repeat(64);
        use Transition::*;
        let journal = WorkflowJournal::open(&store, key, scope.execution).unwrap();
        for (i, transition) in [
            Activated,
            Started {
                node: "prepare_workspace".into(),
            },
            WorkspacePrepared {
                node: "prepare_workspace".into(),
                digest: digest.clone(),
            },
            Traversed {
                edge: "prepare_workspace.decompose".into(),
            },
            Started {
                node: "decompose".into(),
            },
            TaskGraphProduced {
                node: "decompose".into(),
                digest: digest.clone(),
            },
            Traversed {
                edge: "decompose.implement_children".into(),
            },
            Started {
                node: scope.group.clone(),
            },
            TaskGroupExpanded {
                node: scope.group.clone(),
                digest,
            },
            ChildStarted {
                node: scope.group.clone(),
                task: scope.child,
                attempt: scope.attempt,
            },
            ChildFinished {
                node: scope.group.clone(),
                task: scope.child,
                attempt: scope.attempt,
                verified_head: None,
            },
        ]
        .into_iter()
        .enumerate()
        {
            journal
                .append(observation(i as u64 + 1, transition))
                .unwrap();
        }
        let original = journal.read().unwrap();
        let remote = Uuid::new_v4();
        observe_remote_recovery(&store, &scope, remote, None).unwrap();
        observe_remote_recovery(&store, &scope, remote, None).unwrap();
        assert!(observe_remote_recovery(&store, &scope, Uuid::new_v4(), None).is_err());
        observe_remote_recovery(
            &store,
            &scope,
            remote,
            Some(ExecutionLifecycleV1::Succeeded),
        )
        .unwrap();

        // A failed reconnect has no new evidence. A conflicting worker response
        // cannot replace an already recorded terminal state.
        observe_remote_recovery(&store, &scope, remote, None).unwrap();
        assert!(
            observe_remote_recovery(&store, &scope, remote, Some(ExecutionLifecycleV1::Failed))
                .is_err()
        );

        let reopened = WorkflowJournal::open(&store, key, scope.execution).unwrap();
        let observations = reopened.read().unwrap();
        assert_eq!(observations.len(), original.len() + 2);
        assert_eq!(
            serde_json::to_vec(&observations[..original.len()]).unwrap(),
            serde_json::to_vec(&original).unwrap(),
        );
        let replayed =
            ExecutionView::replay(&definition.graph, scope.execution, &observations).unwrap();
        assert_eq!(
            replayed.child_attempts[&(scope.group.clone(), scope.child)].state,
            ChildState::RemoteRecovery {
                execution: remote,
                observed: Some(ExecutionLifecycleV1::Succeeded)
            },
        );
        assert!(
            reopened
                .append(observation(
                    observations.len() as u64 + 1,
                    ChildStarted {
                        node: scope.group.clone(),
                        task: scope.child,
                        attempt: Uuid::new_v4()
                    },
                ))
                .is_err()
        );
        assert_eq!(reopened.read().unwrap().len(), observations.len());
    }
}
