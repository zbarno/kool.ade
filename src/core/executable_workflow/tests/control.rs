use super::*;
use crate::core::executable_workflow::{
    ExecutionView, NodeStatus, ObservedEvent, RunControl, Transition,
};
use uuid::Uuid;

#[test]
fn suspended_run_preserves_in_flight_observations_and_cancel_fences_resume() {
    let graph = parse(&serde_json::from_slice(COMPILED).unwrap()).unwrap();
    let execution = Uuid::new_v4();
    let project = |events: &[Transition]| {
        let history = events
            .iter()
            .enumerate()
            .map(|(index, transition)| ObservedEvent {
                schema_version: 1,
                execution,
                graph_digest: graph.digest().into(),
                sequence: index as u64 + 1,
                observed_at: chrono::Utc::now(),
                transition: transition.clone(),
            })
            .collect::<Vec<_>>();
        ExecutionView::replay(&graph, execution, &history)
    };
    use Transition::*;
    let mut events = vec![
        Activated,
        Started {
            node: "discover".into(),
        },
        Paused,
    ];
    for event in [Resumed, Cancelled { generation: 1 }] {
        let mut next = events.clone();
        next.push(event);
        assert!(project(&next).is_ok());
    }
    events.push(Cancelled { generation: 1 });
    events.push(Succeeded {
        node: "discover".into(),
    });
    let cancelled = project(&events).unwrap();
    assert_eq!(cancelled.control, RunControl::Cancelled { generation: 1 });
    assert_eq!(cancelled.nodes["discover"], NodeStatus::Succeeded);
    for event in [
        Resumed,
        Paused,
        Cancelled { generation: 2 },
        Traversed {
            edge: "discover.approve".into(),
        },
    ] {
        let mut next = events.clone();
        next.push(event);
        assert!(project(&next).is_err());
    }
    let mut paused = vec![Activated, Paused];
    paused.push(Started {
        node: "discover".into(),
    });
    assert!(project(&paused).is_err());
    paused.insert(2, Resumed);
    assert!(project(&paused).is_ok());
}

#[test]
fn revision_checkpoint_keeps_an_existing_publication_bound_to_its_execution() {
    let graph = parse(&serde_json::from_slice(COMPILED).unwrap()).unwrap();
    let mut view = ExecutionView::replay(&graph, Uuid::new_v4(), &[]).unwrap();
    view.control = RunControl::Paused;
    assert!(view.check_revision_checkpoint().is_ok());

    view.artifacts
        .entry("publish".into())
        .or_default()
        .insert("pull_request_ref".into(), "a".repeat(64));
    assert!(
        view.check_revision_checkpoint()
            .unwrap_err()
            .contains("existing pull request")
    );
}

/// Exercise the write-once journal across reopen because replay alone cannot
/// check the stored definition version or prove rejected appends left no file.
/// Uses one synthetic private directory and no external service.
#[test]
fn supersession_fences_a_settled_historical_execution_after_reopen() {
    use crate::{
        artifacts::planning_store::{PlanningStore, StoreMode},
        core::{
            executable_workflow::{
                DefinitionKey, ImplementationMigration, PlanningRun, StoredDefinition,
                WorkflowJournal,
                revisions::migration::{self, ApprovedMigration, Proposal},
            },
            lifecycle::{GateActor, GateDecision, GateReceipt},
        },
    };
    use Transition::*;
    use std::num::NonZeroU32;

    let dir = tempfile::tempdir().unwrap();
    let store = PlanningStore::new(Uuid::new_v4(), dir.path(), StoreMode::ManagedLocal);
    let key = DefinitionKey {
        task_intent: Uuid::new_v4(),
        phase: SourceFile::Planning,
        version: NonZeroU32::MIN,
    };
    StoredDefinition::create(&store, key, SOURCE, std::str::from_utf8(COMPILED).unwrap()).unwrap();
    let definition = StoredDefinition::load(&store, key).unwrap();
    let execution = Uuid::new_v4();
    let journal = || WorkflowJournal::open(&store, key, execution).unwrap();
    let record = |sequence, transition| ObservedEvent {
        schema_version: 1,
        execution,
        graph_digest: definition.graph.digest().into(),
        sequence,
        observed_at: chrono::Utc::now(),
        transition,
    };
    let next_version = NonZeroU32::new(2).unwrap();
    let replacement = Uuid::new_v4();
    let supersede =
        |replacement_version, replacement_execution, migration_digest: &str| Superseded {
            replacement_version,
            replacement_execution,
            migration_digest: migration_digest.into(),
        };
    let target = DefinitionKey {
        version: next_version,
        ..key
    };
    let mut proposal = Proposal {
        old_definition: key,
        old_execution: execution,
        settled_sequence: 4,
        old_graph_sha256: definition.graph.digest().into(),
        replacement_definition: target,
        replacement_execution: replacement,
        replacement_graph_sha256: definition.graph.digest().into(),
        replacement_origin_sha256: None,
        task_graph_reuse: None,
        plan_sha256: "b".repeat(64),
        git_intent_revision: "scope-v1".into(),
        inputs: None,
    };
    let old_bytes = serde_json::to_vec(&proposal).unwrap();
    assert!(
        !serde_json::from_slice::<serde_json::Value>(&old_bytes)
            .unwrap()
            .as_object()
            .unwrap()
            .contains_key("inputs")
    );
    let saved: Proposal = serde_json::from_slice(&old_bytes).unwrap();
    assert_eq!(saved.subject().unwrap(), proposal.subject().unwrap());
    proposal.inputs = Some(migration::RevisionInputs {
        predecessor_sha256: "c".repeat(64),
        replacement_sha256: "d".repeat(64),
        replacement_scope: Some(migration::ReplacementScope {
            plan_sha256: "e".repeat(64),
            git_intent_revision: "scope-v2".into(),
        }),
    });
    assert_ne!(saved.subject().unwrap(), proposal.subject().unwrap());
    let subject = proposal.subject().unwrap();
    let valid = supersede(next_version, replacement, &subject);
    let mut approved = ApprovedMigration {
        proposal,
        approval: GateReceipt {
            receipt_uid: Uuid::new_v4().to_string(),
            subject_uid: replacement.to_string(),
            subject_sha256: subject.clone(),
            actor: GateActor::ApplicationPolicy,
            decision: GateDecision::Approved,
            recorded_at_unix_ms: 1,
            evidence_refs: vec![format!(
                "user-action:activate-workflow-revision:{replacement}"
            )],
            prompt_sha256: None,
            prompt_manifest: None,
            reviewer_run_id: None,
            author_run_id: None,
            reviewer_session_id: None,
            author_session_id: None,
        },
    };
    let approval_path = migration::relative_path(key, execution, &subject);
    journal().append(record(1, Activated)).unwrap();
    assert!(journal().append(record(2, valid.clone())).is_err());
    journal()
        .append(record(
            2,
            Started {
                node: "discover".into(),
            },
        ))
        .unwrap();
    journal().append(record(3, Paused)).unwrap();
    assert!(journal().append(record(4, valid.clone())).is_err());
    journal()
        .append(record(
            4,
            Succeeded {
                node: "discover".into(),
            },
        ))
        .unwrap();
    for invalid in [
        supersede(key.version, replacement, &subject),
        supersede(next_version, execution, &subject),
        supersede(next_version, replacement, "bad digest"),
    ] {
        assert!(journal().append(record(5, invalid)).is_err());
    }
    assert!(journal().append(record(5, valid.clone())).is_err());
    store
        .atomic_create(&approval_path, &serde_json::to_vec(&approved).unwrap())
        .unwrap();
    assert!(journal().append(record(5, valid.clone())).is_err());
    approved.approval.actor = GateActor::User;
    store
        .atomic_write(&approval_path, &serde_json::to_vec(&approved).unwrap())
        .unwrap();
    assert!(journal().append(record(5, valid.clone())).is_err());
    StoredDefinition::create(
        &store,
        target,
        SOURCE,
        std::str::from_utf8(COMPILED).unwrap(),
    )
    .unwrap();
    journal().append(record(5, valid)).unwrap();
    let history = journal().read().unwrap();
    assert_eq!(history.len(), 5);
    assert!(journal().append(record(6, Resumed)).is_err());
    assert!(
        journal()
            .append(record(6, Cancelled { generation: 1 }))
            .is_err()
    );
    assert_eq!(journal().read().unwrap().len(), 5);
    let historic = ExecutionView::replay(&definition.graph, execution, &history).unwrap();
    assert_eq!(historic.nodes["discover"], NodeStatus::Succeeded);
    assert_eq!(
        historic.control,
        RunControl::Superseded {
            replacement_version: next_version
        },
    );
    assert!(!historic.control.allows_dispatch());
    let active = ImplementationMigration {
        version: next_version,
        predecessor: PlanningRun {
            version: key.version,
            execution,
        },
        proposal_sha256: subject,
    };
    assert!(
        migration::verify_active_implementation(
            &store,
            target,
            replacement,
            &active,
            &"e".repeat(64),
            "scope-v2",
            &"d".repeat(64),
        )
        .is_ok()
    );
    assert!(
        migration::verify_active_implementation(
            &store,
            target,
            replacement,
            &active,
            &"b".repeat(64),
            "scope-v1",
            &"d".repeat(64),
        )
        .is_err()
    );
    assert!(
        migration::verify_active_implementation(
            &store,
            target,
            replacement,
            &active,
            &"e".repeat(64),
            "scope-v2",
            &"c".repeat(64),
        )
        .is_err()
    );
    assert_eq!(
        StoredDefinition::load(&store, key).unwrap().python_source(),
        SOURCE
    );
}
