use crate::core::executable_workflow::ExecutionView;
use crate::core::executable_workflow::feature::group::recovery::{
    observe_remote_recovery, resolve_remote_failure,
};
use crate::core::executable_workflow::{WorkflowJournal, feature::group::recovery::tests::support};
use crate::execution::session::AuthorizationGenerationVerifier;
use crate::{core::executable_workflow::ChildState, execution::contract::ExecutionLifecycleV1};
use uuid::Uuid;

mod settlement_negative;

/// Production boundary: durable remote observations remain bound to one saved child attempt.
/// Replay-only checks cannot prove append idempotency; this uses local stores, no SSH/provider.
#[test]
fn unresolved_child_observation_survives_reopen_and_rejects_conflicting_worker_state() {
    let support::WorkflowFixture {
        _temporary,
        store,
        key,
        definition,
        scope,
    } = support::workflow();
    let state = tempfile::tempdir().unwrap();
    let task = scope.planning_uid.as_ref().unwrap().clone();
    let claim = crate::core::task_claim::ClaimRequest::new_at(
        state.path().to_path_buf(),
        store.project_id,
        task.clone(),
    );
    let lease = crate::core::task_claim::ClaimLeaseHandle::new(claim.acquire().unwrap());
    lease.bind_workflow_child(scope.clone()).unwrap();
    let worker = Uuid::new_v4().to_string();
    let dispatch = crate::execution::backend::ExecutionHandleV1 {
        execution_id: Uuid::new_v4().to_string(),
        task_id: task.clone(),
        target: crate::execution::contract::ExecutionTarget::remote(worker.clone()),
        request_sequence: 1,
    };
    let attempt_id = Uuid::new_v4().to_string();
    let fingerprint = "SHA256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
    let generation = lease
        .begin_remote_attempt(&attempt_id, &worker, fingerprint)
        .unwrap();
    let workspace = crate::execution::contract::WorkspaceRef {
        project_id: scope.project.to_string(),
        task_id: task,
        source_sha: "a".repeat(40),
    };
    let proof = support::pre_command_proof(&dispatch, &generation, &workspace);
    let mut request = support::pre_command_request(&dispatch, &generation, &workspace);
    request.target = dispatch.target.clone();
    request.controller_target_id = None;
    lease
        .mark_remote_attempt_started(&dispatch, &request, &workspace, &generation)
        .unwrap();
    drop(lease);
    settlement_negative::rejects_invalid_marker_inputs(settlement_negative::Context {
        claim: &claim,
        dispatch: &dispatch,
        attempt_id: &attempt_id,
        generation: &generation,
        fingerprint,
        workspace: &workspace,
        scope: &scope,
        store: &store,
        remote: Uuid::parse_str(&dispatch.execution_id).unwrap(),
        proof: &proof,
    });

    let journal = WorkflowJournal::open(&store, key, scope.execution).unwrap();
    let remote = Uuid::parse_str(&dispatch.execution_id).unwrap();
    observe_remote_recovery(&store, &scope, remote, None).unwrap();
    let observed = journal.read().unwrap();
    observe_remote_recovery(&store, &scope, remote, None).unwrap();
    assert_eq!(journal.read().unwrap().len(), observed.len());
    observe_remote_recovery(&store, &scope, remote, Some(ExecutionLifecycleV1::Failed)).unwrap();
    let terminal = journal.read().unwrap();
    let conflict = observe_remote_recovery(
        &store,
        &scope,
        remote,
        Some(ExecutionLifecycleV1::Succeeded),
    )
    .unwrap_err()
    .to_string();
    assert!(
        conflict.contains("remote recovery contradicts the prior terminal state"),
        "a different terminal worker state must be rejected specifically: {conflict}"
    );
    assert_eq!(journal.read().unwrap().len(), terminal.len());
    let replayed = ExecutionView::replay(&definition.graph, scope.execution, &terminal).unwrap();
    assert!(matches!(
        &replayed.child_attempts[&(scope.group.clone(), scope.child)].state,
        ChildState::RemoteRecovery {
            execution,
            observed: Some(ExecutionLifecycleV1::Failed),
        } if *execution == remote
    ));
    assert!(
        claim.acquire().is_err(),
        "unresolved recovery retains the claim fence"
    );
    let reopened = WorkflowJournal::open(&store, key, scope.execution).unwrap();
    assert_eq!(
        serde_json::to_vec(&reopened.read().unwrap()).unwrap(),
        serde_json::to_vec(&terminal).unwrap()
    );
}
