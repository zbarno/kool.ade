use super::*;
use crate::execution::session::AuthorizationGenerationVerifier;

mod rejections;

#[test]
fn pre_command_failure_rejects_collection_with_a_clean_failed_record() {
    use crate::execution::{
        backend::ExecutionHandleV1,
        contract::{ExecutionLifecycleV1 as Lifecycle, ExecutionTarget, WorkspaceRef},
    };

    let handle = ExecutionHandleV1 {
        execution_id: Uuid::new_v4().to_string(),
        task_id: Uuid::new_v4().to_string(),
        target: ExecutionTarget::remote(Uuid::new_v4().to_string()),
        request_sequence: 1,
    };
    let workspace = WorkspaceRef {
        project_id: Uuid::new_v4().to_string(),
        task_id: handle.task_id.clone(),
        source_sha: "a".repeat(40),
    };
    let generation = Uuid::new_v4().to_string();
    let error = support::pre_command_proof_with_lifecycle(
        &handle,
        &generation,
        &workspace,
        &[
            Lifecycle::Queued,
            Lifecycle::Preparing,
            Lifecycle::Running,
            Lifecycle::Collecting,
            Lifecycle::Failed,
        ],
    )
    .expect_err("collection means execution reached completion or cancellation");
    assert!(error.to_string().contains("reached collection"));
}

#[test]
fn pre_command_failure_rejects_cancelled_and_timed_out_failures_with_false_flags() {
    use crate::execution::{
        backend::ExecutionHandleV1,
        contract::{ExecutionLifecycleV1 as Lifecycle, ExecutionTarget, WorkspaceRef},
        errors::ExecutionErrorKind,
    };

    let handle = ExecutionHandleV1 {
        execution_id: Uuid::new_v4().to_string(),
        task_id: Uuid::new_v4().to_string(),
        target: ExecutionTarget::remote(Uuid::new_v4().to_string()),
        request_sequence: 1,
    };
    let workspace = WorkspaceRef {
        project_id: Uuid::new_v4().to_string(),
        task_id: handle.task_id.clone(),
        source_sha: "a".repeat(40),
    };
    let generation = Uuid::new_v4().to_string();
    for failure_kind in [
        ExecutionErrorKind::Cancelled,
        ExecutionErrorKind::DeadlineExceeded,
    ] {
        let error = support::pre_command_proof_with_failure_kind(
            &handle,
            &generation,
            &workspace,
            &[
                Lifecycle::Queued,
                Lifecycle::Preparing,
                Lifecycle::Running,
                Lifecycle::Failed,
            ],
            failure_kind,
        )
        .expect_err("cancellation and timeout failures cannot prove safe pre-command retry");
        assert!(error.to_string().contains("proven pre-command failure"));
    }
}

/// A synthetic journal without its parent workflow assignment must never authorize settlement.
/// The positive path is covered by the scripted repository fixture, which creates the
/// approved implementation input and matching expanded child assignment.
#[test]
fn synthetic_child_scope_cannot_settle_without_parent_work_record() {
    let support::WorkflowFixture {
        _temporary,
        store,
        key,
        scope,
        ..
    } = support::workflow();
    let state = tempfile::tempdir().unwrap();
    let task = scope.planning_uid.as_ref().unwrap().clone();
    let claim = crate::core::task_claim::ClaimRequest::new_at(
        state.path().to_path_buf(),
        scope.project,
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
    proof
        .validate_for(&dispatch, &generation, &workspace)
        .unwrap();
    let wire = serde_json::to_vec(&proof).unwrap();
    let wire_text = String::from_utf8(wire.clone()).unwrap();
    assert!(wire.len() < 4096, "proof should fit in a protocol frame");
    for private_request_field in [
        "\"request\"",
        "\"stdin\"",
        "\"argv\"",
        "environment_allowlist",
        "workspace_manifest",
        "synthetic-proof-input",
    ] {
        assert!(!wire_text.contains(private_request_field));
    }
    let mut request = support::pre_command_request(&dispatch, &generation, &workspace);
    request.target = dispatch.target.clone();
    request.controller_target_id = None;
    lease
        .mark_remote_attempt_started(&dispatch, &request, &workspace, &generation)
        .unwrap();
    drop(lease);

    rejections::rejects_mismatched_settlement_evidence(rejections::Context {
        claim: &claim,
        dispatch: &dispatch,
        attempt_id: &attempt_id,
        generation: &generation,
        fingerprint,
        workspace: &workspace,
        scope: &scope,
        proof: &proof,
    });
    let remote = Uuid::parse_str(&dispatch.execution_id).unwrap();
    observe_remote_recovery(
        &store,
        &scope,
        remote,
        Some(crate::execution::contract::ExecutionLifecycleV1::Failed),
    )
    .unwrap();
    let before = WorkflowJournal::open(&store, key, scope.execution)
        .unwrap()
        .read()
        .unwrap();
    let error = resolve_remote_failure(&store, &scope, remote, &proof.record_sha256).unwrap_err();
    assert!(
        error
            .downcast_ref::<crate::artifacts::planning_store::StoreError>()
            .is_some_and(|error| matches!(
                error,
                crate::artifacts::planning_store::StoreError::Io { source, .. }
                    if source.kind() == std::io::ErrorKind::NotFound
            )),
        "settlement must reject the missing parent workflow record specifically"
    );
    assert_eq!(
        WorkflowJournal::open(&store, key, scope.execution)
            .unwrap()
            .read()
            .unwrap()
            .len(),
        before.len(),
        "rejected settlement must not append a resolution event"
    );
    assert!(claim.acquire().is_err(), "rejection keeps the claim fenced");
}
