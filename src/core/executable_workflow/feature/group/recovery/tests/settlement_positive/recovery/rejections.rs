use super::*;
use crate::execution::contract::ExecutionLifecycleV1;

pub(super) struct Context<'a> {
    pub(super) claim: &'a crate::core::task_claim::ClaimRequest,
    pub(super) dispatch: &'a crate::execution::backend::ExecutionHandleV1,
    pub(super) attempt_id: &'a str,
    pub(super) generation: &'a str,
    pub(super) fingerprint: &'a str,
    pub(super) workspace: &'a crate::execution::contract::WorkspaceRef,
    pub(super) scope: &'a crate::persistence::telemetry::record::WorkflowChild,
    pub(super) proof: &'a crate::execution::remote::protocol::PreCommandFailureProofV1,
}

pub(super) fn rejects_mismatched_settlement_evidence(context: Context<'_>) {
    let Context {
        claim,
        dispatch,
        attempt_id,
        generation,
        fingerprint,
        workspace,
        scope,
        proof,
    } = context;
    let mut bad_proof = support::pre_command_proof(dispatch, generation, workspace);
    bad_proof.command_started = true;
    let callback_called = std::cell::Cell::new(false);
    assert!(
        claim
            .reconcile_remote_failure(
                crate::core::task_claim::RemoteFailureSettlement {
                    handle: dispatch,
                    attempt_id,
                    authorization_generation: generation,
                    worker_host_key_fingerprint: fingerprint,
                    workspace,
                    proof: Some(&bad_proof),
                    state: ExecutionLifecycleV1::Failed,
                    scope,
                },
                || {
                    callback_called.set(true);
                    Ok(())
                }
            )
            .is_err()
    );
    assert!(!callback_called.get());
    assert!(claim.acquire().is_err());

    let wrong_generation = Uuid::new_v4().to_string();
    let wrong_generation_proof = support::pre_command_proof(dispatch, &wrong_generation, workspace);
    assert!(
        claim
            .reconcile_remote_failure(
                crate::core::task_claim::RemoteFailureSettlement {
                    handle: dispatch,
                    attempt_id,
                    authorization_generation: &wrong_generation,
                    worker_host_key_fingerprint: fingerprint,
                    workspace,
                    proof: Some(&wrong_generation_proof),
                    state: ExecutionLifecycleV1::Failed,
                    scope,
                },
                || {
                    callback_called.set(true);
                    Ok(())
                }
            )
            .is_err()
    );
    let mut wrong_workspace = workspace.clone();
    wrong_workspace.source_sha = "d".repeat(40);
    let wrong_workspace_proof = support::pre_command_proof(dispatch, generation, &wrong_workspace);
    assert!(
        claim
            .reconcile_remote_failure(
                crate::core::task_claim::RemoteFailureSettlement {
                    handle: dispatch,
                    attempt_id,
                    authorization_generation: generation,
                    worker_host_key_fingerprint: fingerprint,
                    workspace: &wrong_workspace,
                    proof: Some(&wrong_workspace_proof),
                    state: ExecutionLifecycleV1::Failed,
                    scope,
                },
                || {
                    callback_called.set(true);
                    Ok(())
                }
            )
            .is_err()
    );
    assert!(!callback_called.get());

    let mut wrong_digest = proof.clone();
    wrong_digest.canonical_request_sha256 = "0".repeat(64);
    assert!(
        claim
            .reconcile_remote_failure(
                crate::core::task_claim::RemoteFailureSettlement {
                    handle: dispatch,
                    attempt_id,
                    authorization_generation: generation,
                    worker_host_key_fingerprint: fingerprint,
                    workspace,
                    proof: Some(&wrong_digest),
                    state: ExecutionLifecycleV1::Failed,
                    scope,
                },
                || {
                    callback_called.set(true);
                    Ok(())
                }
            )
            .is_err()
    );
    assert!(!callback_called.get());
}
