use super::*;
use crate::{
    core::{executable_workflow::feature::group, task_claim::RemoteFailureSettlement},
    execution::{
        contract::{ExecutionLifecycleV1, WorkspaceRef},
        session::AuthorizationGenerationVerifier,
    },
};

mod cancellation;

/// Production boundary: the real approved implementation assignment, expanded task DAG,
/// lifecycle task and claim journal. Replay tests cannot prove these authorities agree.
/// This scripted repository fixture uses rootless Docker with the locked Python image (about
/// two minutes warm); settlement itself needs no live provider or network.
pub(super) fn settle_real_child(
    store: &crate::artifacts::planning_store::PlanningStore,
    key: crate::core::executable_workflow::DefinitionKey,
    execution: Uuid,
    code_root: &std::path::Path,
    metadata: &crate::artifacts::task_docs::TaskMetadata,
    ticket: &str,
    cancel_after_retry: bool,
) {
    let slot = Arc::new(
        group::claim(store, Some(&metadata.uid), Some(metadata), ticket)
            .unwrap()
            .expect("the approved active group assigns this child"),
    );
    let attempt = slot.attempt();
    let prerequisite = attempt
        .prerequisite_base(
            code_root,
            std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        )
        .unwrap();
    let source_sha = match prerequisite {
        Some(prerequisite) => {
            assert!(
                !metadata.dependency_uids.is_empty(),
                "only dependent tasks may integrate reviewed prerequisites"
            );
            prerequisite.commit
        }
        None => {
            assert!(
                metadata.dependency_uids.is_empty(),
                "generated dependent tasks must integrate their reviewed prerequisites"
            );
            metadata
                .source_sha
                .clone()
                .expect("root task metadata records its source revision")
        }
    };
    let scope = attempt.telemetry_scope();
    assert_ne!(
        scope.child.to_string(),
        scope.planning_uid.as_deref().unwrap(),
        "generated dependent recovery must preserve split lifecycle and planning IDs"
    );

    let state = tempfile::tempdir().unwrap();
    let task = scope.planning_uid.as_ref().unwrap().clone();
    let claim = crate::core::task_claim::ClaimRequest::new_at(
        state.path().to_path_buf(),
        scope.project,
        task.clone(),
    );
    let lease = crate::core::task_claim::ClaimLeaseHandle::new(claim.acquire().unwrap());
    lease.bind_workflow_child(scope.clone()).unwrap();
    attempt.started().unwrap();
    let worker = Uuid::new_v4().to_string();
    let dispatch = crate::execution::backend::ExecutionHandleV1 {
        execution_id: Uuid::new_v4().to_string(),
        task_id: task,
        target: crate::execution::contract::ExecutionTarget::remote(worker.clone()),
        request_sequence: 1,
    };
    let claim_attempt = Uuid::new_v4().to_string();
    let fingerprint = "SHA256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
    let generation = lease
        .begin_remote_attempt(&claim_attempt, &worker, fingerprint)
        .unwrap();
    let workspace = WorkspaceRef {
        project_id: scope.project.to_string(),
        task_id: dispatch.task_id.clone(),
        source_sha,
    };
    let proof = group::recovery_test_support::pre_command_proof(&dispatch, &generation, &workspace);
    let mut request =
        group::recovery_test_support::pre_command_request(&dispatch, &generation, &workspace);
    request.target = dispatch.target.clone();
    request.controller_target_id = None;
    lease
        .mark_remote_attempt_started(&dispatch, &request, &workspace, &generation)
        .unwrap();
    attempt.finished(None).unwrap();
    let unresolved = lease.unresolved_workflow_execution(&scope).unwrap();
    assert_eq!(
        unresolved,
        Some(Uuid::parse_str(&dispatch.execution_id).unwrap())
    );
    let remote = unresolved.unwrap();
    group::observe_remote_recovery(store, &scope, remote, None).unwrap();
    drop(lease);

    group::observe_remote_recovery(store, &scope, remote, Some(ExecutionLifecycleV1::Failed))
        .unwrap();
    let settle = || {
        claim.reconcile_remote_failure(
            RemoteFailureSettlement {
                handle: &dispatch,
                attempt_id: &claim_attempt,
                authorization_generation: &generation,
                worker_host_key_fingerprint: fingerprint,
                workspace: &workspace,
                proof: Some(&proof),
                state: ExecutionLifecycleV1::Failed,
                scope: &scope,
            },
            || group::resolve_remote_failure(store, &scope, remote, &proof.record_sha256),
        )
    };

    let journal =
        crate::core::executable_workflow::WorkflowJournal::open(store, key, execution).unwrap();
    let before = journal.read().unwrap();
    let crashed = claim.reconcile_remote_failure(
        RemoteFailureSettlement {
            handle: &dispatch,
            attempt_id: &claim_attempt,
            authorization_generation: &generation,
            worker_host_key_fingerprint: fingerprint,
            workspace: &workspace,
            proof: Some(&proof),
            state: ExecutionLifecycleV1::Failed,
            scope: &scope,
        },
        || {
            group::resolve_remote_failure(store, &scope, remote, &proof.record_sha256)?;
            panic!("simulated crash after workflow journal commit");
        },
    );
    assert!(crashed.is_err());
    assert!(
        crashed
            .unwrap_err()
            .to_string()
            .contains("callback panicked"),
        "the crash must occur after the journal commit and before marker removal"
    );
    assert!(
        claim.acquire().is_err(),
        "the pending marker retains the claim fence"
    );
    assert_eq!(
        journal.read().unwrap().len(),
        before.len() + 1,
        "the settlement event is durable before marker removal"
    );

    if cancel_after_retry {
        let sequence = journal.read().unwrap().last().unwrap().sequence + 1;
        journal
            .append(crate::core::executable_workflow::ObservedEvent {
                schema_version: 1,
                execution,
                graph_digest: crate::core::executable_workflow::StoredDefinition::load(store, key)
                    .unwrap()
                    .graph
                    .digest()
                    .into(),
                sequence,
                observed_at: chrono::Utc::now(),
                transition: crate::core::executable_workflow::Transition::Cancelled {
                    generation: 1,
                },
            })
            .unwrap();
        let cancelled = settle().unwrap_err().to_string();
        assert!(
            cancelled.contains("workflow is cancelled, paused, or superseded"),
            "durable cancellation must reject settlement after retry readiness: {cancelled}"
        );
        assert!(
            claim.acquire().is_err(),
            "cancellation keeps the claim fence"
        );
        assert_eq!(
            journal.read().unwrap().len(),
            sequence as usize,
            "rejected settlement must not remove its marker or append a resolution"
        );
        return;
    }

    let sequence = journal.read().unwrap().last().unwrap().sequence + 1;
    journal
        .append(crate::core::executable_workflow::ObservedEvent {
            schema_version: 1,
            execution,
            graph_digest: crate::core::executable_workflow::StoredDefinition::load(store, key)
                .unwrap()
                .graph
                .digest()
                .into(),
            sequence,
            observed_at: chrono::Utc::now(),
            transition: crate::core::executable_workflow::Transition::Paused,
        })
        .unwrap();
    let paused = settle().unwrap_err().to_string();
    assert!(
        paused.contains("workflow is cancelled, paused, or superseded"),
        "paused workflow rejection should identify the control gate: {paused}"
    );
    assert!(claim.acquire().is_err(), "pause preserves the claim fence");
    let sequence = journal.read().unwrap().last().unwrap().sequence + 1;
    journal
        .append(crate::core::executable_workflow::ObservedEvent {
            schema_version: 1,
            execution,
            graph_digest: crate::core::executable_workflow::StoredDefinition::load(store, key)
                .unwrap()
                .graph
                .digest()
                .into(),
            sequence,
            observed_at: chrono::Utc::now(),
            transition: crate::core::executable_workflow::Transition::Resumed,
        })
        .unwrap();
    cancellation::assert_tombstones_block_settlement(
        store,
        &scope,
        &claim,
        &crate::persistence::cancelled_work::task_id_for_uid(
            scope.planning_uid.as_deref().unwrap(),
        ),
        &journal,
        remote,
        settle,
    );
    let settled_events = journal.read().unwrap().len();
    settle().unwrap();
    assert_eq!(
        journal.read().unwrap().len(),
        settled_events,
        "restart settles the same proof without duplicating the journal event"
    );
    let mismatched_proof = group::resolve_remote_failure(store, &scope, remote, &"0".repeat(64))
        .unwrap_err()
        .to_string();
    assert!(
        mismatched_proof
            .contains("repeated remote recovery does not match its durable proof digest"),
        "idempotent restart must reject a different proof: {mismatched_proof}"
    );
    drop(claim.acquire().unwrap());
    drop(attempt);
    drop(slot);

    let events = journal.read().unwrap();
    let starts = events
        .iter()
        .filter(|event| {
            matches!(
                &event.transition,
                crate::core::executable_workflow::Transition::ChildStarted { node, task: child, .. }
                    if node == &scope.group && *child == scope.child
            )
        })
        .count();
    assert_eq!(starts, 1, "recovery must not duplicate child execution");
    assert!(
        group::claim(store, Some(&metadata.uid), Some(metadata), ticket)
            .unwrap()
            .is_some()
    );
}
