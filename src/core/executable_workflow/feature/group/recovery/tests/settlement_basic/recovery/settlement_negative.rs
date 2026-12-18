use super::*;

pub(super) struct Context<'a> {
    pub(super) claim: &'a crate::core::task_claim::ClaimRequest,
    pub(super) dispatch: &'a crate::execution::backend::ExecutionHandleV1,
    pub(super) attempt_id: &'a str,
    pub(super) generation: &'a str,
    pub(super) fingerprint: &'a str,
    pub(super) workspace: &'a crate::execution::contract::WorkspaceRef,
    pub(super) scope: &'a crate::persistence::telemetry::record::WorkflowChild,
    pub(super) store: &'a crate::artifacts::planning_store::PlanningStore,
    pub(super) remote: Uuid,
    pub(super) proof: &'a crate::execution::remote::protocol::PreCommandFailureProofV1,
}

pub(super) fn rejects_invalid_marker_inputs(context: Context<'_>) {
    let Context {
        claim,
        dispatch,
        attempt_id,
        generation,
        fingerprint,
        workspace,
        scope,
        store,
        remote,
        proof,
    } = context;
    let callback_called = std::cell::Cell::new(false);
    assert!(
        claim
            .reconcile_remote_failure(
                settlement(
                    None,
                    dispatch,
                    attempt_id,
                    generation,
                    fingerprint,
                    workspace,
                    scope
                ),
                || {
                    callback_called.set(true);
                    Ok(())
                }
            )
            .is_err()
    );
    assert!(claim.acquire().is_err());
    assert!(
        claim
            .reconcile_remote_failure(
                settlement(
                    Some(proof),
                    dispatch,
                    &Uuid::new_v4().to_string(),
                    generation,
                    fingerprint,
                    workspace,
                    scope,
                ),
                || {
                    callback_called.set(true);
                    Ok(())
                }
            )
            .is_err()
    );
    assert!(
        claim
            .reconcile_remote_failure(
                settlement(
                    Some(proof),
                    dispatch,
                    attempt_id,
                    generation,
                    "SHA256:BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB",
                    workspace,
                    scope,
                ),
                || {
                    callback_called.set(true);
                    Ok(())
                }
            )
            .is_err()
    );
    let mut changed_worker = dispatch.clone();
    changed_worker.target =
        crate::execution::contract::ExecutionTarget::remote(Uuid::new_v4().to_string());
    let changed_worker_proof = support::pre_command_proof(&changed_worker, generation, workspace);
    assert!(
        claim
            .reconcile_remote_failure(
                settlement(
                    Some(&changed_worker_proof),
                    &changed_worker,
                    attempt_id,
                    generation,
                    fingerprint,
                    workspace,
                    scope
                ),
                || {
                    callback_called.set(true);
                    Ok(())
                }
            )
            .is_err()
    );
    let mut stale_scope = scope.clone();
    stale_scope.attempt = Uuid::new_v4();
    assert!(
        claim
            .reconcile_remote_failure(
                settlement(
                    Some(proof),
                    dispatch,
                    attempt_id,
                    generation,
                    fingerprint,
                    workspace,
                    &stale_scope
                ),
                || {
                    callback_called.set(true);
                    Ok(())
                }
            )
            .is_err()
    );
    assert!(
        claim
            .reconcile_remote_failure(
                crate::core::task_claim::RemoteFailureSettlement {
                    handle: dispatch,
                    attempt_id,
                    authorization_generation: generation,
                    worker_host_key_fingerprint: fingerprint,
                    workspace,
                    proof: Some(proof),
                    state: ExecutionLifecycleV1::Queued,
                    scope,
                },
                || {
                    callback_called.set(true);
                    Ok(())
                }
            )
            .is_err()
    );

    observe_remote_recovery(store, scope, remote, None).unwrap();
    observe_remote_recovery(store, scope, remote, None).unwrap();
    assert!(observe_remote_recovery(store, scope, Uuid::new_v4(), None).is_err());
    observe_remote_recovery(store, scope, remote, Some(ExecutionLifecycleV1::Failed)).unwrap();
    observe_remote_recovery(store, scope, remote, None).unwrap();
    assert!(
        observe_remote_recovery(store, scope, remote, Some(ExecutionLifecycleV1::Succeeded))
            .is_err()
    );
    assert!(
        claim
            .reconcile_remote_failure(
                crate::core::task_claim::RemoteFailureSettlement {
                    state: ExecutionLifecycleV1::Succeeded,
                    ..settlement(
                        Some(proof),
                        dispatch,
                        attempt_id,
                        generation,
                        fingerprint,
                        workspace,
                        scope
                    )
                },
                || {
                    callback_called.set(true);
                    resolve_remote_failure(store, scope, remote, &proof.record_sha256)
                }
            )
            .is_err()
    );
    for terminal in [
        ExecutionLifecycleV1::Cancelled,
        ExecutionLifecycleV1::Interrupted,
    ] {
        assert!(
            claim
                .reconcile_remote_failure(
                    crate::core::task_claim::RemoteFailureSettlement {
                        state: terminal,
                        ..settlement(
                            Some(proof),
                            dispatch,
                            attempt_id,
                            generation,
                            fingerprint,
                            workspace,
                            scope
                        )
                    },
                    || {
                        callback_called.set(true);
                        Ok(())
                    }
                )
                .is_err()
        );
    }
    assert!(
        !callback_called.get(),
        "invalid settlement must not enter callback"
    );
}

fn settlement<'a>(
    proof: Option<&'a crate::execution::remote::protocol::PreCommandFailureProofV1>,
    handle: &'a crate::execution::backend::ExecutionHandleV1,
    attempt_id: &'a str,
    generation: &'a str,
    fingerprint: &'a str,
    workspace: &'a crate::execution::contract::WorkspaceRef,
    scope: &'a crate::persistence::telemetry::record::WorkflowChild,
) -> crate::core::task_claim::RemoteFailureSettlement<'a> {
    crate::core::task_claim::RemoteFailureSettlement {
        handle,
        attempt_id,
        authorization_generation: generation,
        worker_host_key_fingerprint: fingerprint,
        workspace,
        proof,
        state: ExecutionLifecycleV1::Failed,
        scope,
    }
}
