//! Observe the prior execution without granting a replacement lease.
use crate::{
    core::task_claim::ClaimError,
    execution::{
        backend::ExecutionHandleV1,
        contract::{
            EventPageRequestV1, EventStreamValidator, ExecutionEventKindV1, ExecutionEventV1,
            ExecutionLifecycleV1, ExecutionTarget,
        },
        remote::{client::RemoteWorkerClient, protocol::EnvelopeKindV1, ssh::SshWorkerConfig},
    },
};

pub(super) fn observe(
    store: &crate::artifacts::planning_store::PlanningStore,
    claim: &crate::core::task_claim::ClaimRequest,
    cancellation: &std::sync::atomic::AtomicBool,
    error: &mut ClaimError,
) -> bool {
    if let ClaimError::UnresolvedRemote {
        attempt_id,
        authorization_generation,
        worker_host_key_fingerprint,
        handle,
        workspace,
        observation,
        workflow_child,
    } = error
    {
        if cancellation.load(std::sync::atomic::Ordering::SeqCst) {
            *observation = Some("Remote recovery was cancelled before contacting the worker.");
            return false;
        }
        let result = original_worker_state_for_identity(handle, worker_host_key_fingerprint);
        if let (Ok(Some((ExecutionLifecycleV1::Failed, terminal_cursor))), Some(scope)) =
            (&result, workflow_child.as_deref())
            && let Ok(execution) = uuid::Uuid::parse_str(&handle.execution_id)
        {
            if cancellation.load(std::sync::atomic::Ordering::SeqCst) {
                *observation =
                    Some("Remote recovery was cancelled before inspecting worker evidence.");
                return false;
            }
            let proof = pre_command_failure_proof_for_identity(
                handle,
                worker_host_key_fingerprint,
                authorization_generation,
                workspace,
                attempt_id,
                scope,
            )
            .and_then(|proof| {
                anyhow::ensure!(
                    proof.event_cursor == *terminal_cursor,
                    "worker proof does not match the authenticated terminal journal cursor"
                );
                Ok(proof)
            });
            let observed =
                crate::core::executable_workflow::feature::group::observe_remote_recovery(
                    store,
                    scope,
                    execution,
                    Some(ExecutionLifecycleV1::Failed),
                );
            if observed.is_ok()
                && proof.is_ok()
                && !cancellation.load(std::sync::atomic::Ordering::SeqCst)
                && claim
                    .reconcile_remote_failure(
                        crate::core::task_claim::RemoteFailureSettlement {
                        handle,
                        attempt_id,
                        authorization_generation,
                        worker_host_key_fingerprint,
                        workspace,
                        proof: proof.as_ref().ok(),
                        state: ExecutionLifecycleV1::Failed,
                        scope,
                        },
                        || {
                            anyhow::ensure!(
                                !cancellation.load(std::sync::atomic::Ordering::SeqCst),
                                "remote recovery was cancelled before workflow settlement"
                            );
                            crate::core::executable_workflow::feature::group::resolve_remote_failure(
                                store,
                                scope,
                                execution,
                                &proof.as_ref().expect("proof was validated").record_sha256,
                            )
                        }
                    )
                    .is_ok()
            {
                *observation = Some(
                    "The authenticated worker failure is recorded and its claim is settled. Resume through the normal reviewed workflow to start another attempt.",
                );
                return true;
            }
            *observation = Some(match proof {
                Err(_) => {
                    "The worker reported failure but supplied no valid pre-command proof. The original execution stays fenced; reconnect and reconcile its result."
                }
                Ok(_) => {
                    "The worker proved a pre-command failure, but its exact workflow resolution could not be durably settled. Retry recovery; the original fence remains."
                }
            });
            return false;
        }
        *observation = Some(match &result {
            Ok(Some((state, _))) => describe(*state),
            Ok(None) => "The original worker returned no execution events.",
            Err(_) => {
                "The original worker or its enrolled SSH identity could not be verified. Check the worker enrollment; the child remains fenced."
            }
        });
        if let Some(scope) = workflow_child.as_deref()
            && let Ok(execution) = uuid::Uuid::parse_str(&handle.execution_id)
            && crate::core::executable_workflow::feature::group::observe_remote_recovery(
                store,
                scope,
                execution,
                result.ok().flatten().map(|(state, _)| state),
            )
            .is_err()
        {
            *observation =
                Some("The remote recovery observation could not be saved in workflow history.");
        }
        return false;
    }
    false
}

fn pre_command_failure_proof_for_identity(
    handle: &ExecutionHandleV1,
    expected_host_key_fingerprint: &str,
    authorization_generation: &str,
    workspace: &crate::execution::contract::WorkspaceRef,
    attempt_id: &str,
    scope: &crate::persistence::telemetry::record::WorkflowChild,
) -> anyhow::Result<crate::execution::remote::protocol::PreCommandFailureProofV1> {
    anyhow::ensure!(
        !expected_host_key_fingerprint.is_empty()
            && crate::execution::contract::validate_identifier(authorization_generation).is_ok()
            && crate::execution::contract::validate_identifier(attempt_id).is_ok()
            && scope.project.to_string() == workspace.project_id
            && scope.planning_uid.as_deref() == Some(handle.task_id.as_str()),
        "saved worker recovery identity is incomplete"
    );
    let registration = crate::persistence::remote_workers::get(&handle.target.target_id)?
        .ok_or_else(|| anyhow::anyhow!("Original worker is no longer enrolled"))?;
    anyhow::ensure!(
        registration.host_key_fingerprint == expected_host_key_fingerprint,
        "Original worker SSH identity changed since dispatch"
    );
    let config = SshWorkerConfig::from_registration(&registration)?;
    let mut client = RemoteWorkerClient::connect_for_probe(&config)?;
    anyhow::ensure!(
        config.verified_host_key_fingerprint == expected_host_key_fingerprint,
        "Original worker SSH identity does not match the saved dispatch"
    );
    let response = client.request(
        EnvelopeKindV1::InspectPreCommandFailure,
        &handle.execution_id,
        serde_json::json!({
            "handle": handle,
            "workspace": workspace,
            "authorization_generation": authorization_generation,
        }),
    )?;
    anyhow::ensure!(
        response.kind == EnvelopeKindV1::Acknowledge,
        "worker did not return authenticated pre-command evidence"
    );
    let proof: crate::execution::remote::protocol::PreCommandFailureProofV1 =
        serde_json::from_value(response.payload)?;
    proof.validate_for(handle, authorization_generation, workspace)?;
    Ok(proof)
}

#[cfg(test)]
pub(crate) fn original_worker_state(
    handle: &ExecutionHandleV1,
) -> anyhow::Result<Option<ExecutionLifecycleV1>> {
    let registration = crate::persistence::remote_workers::get(&handle.target.target_id)?
        .ok_or_else(|| anyhow::anyhow!("Original worker is no longer enrolled"))?;
    Ok(
        original_worker_state_for_identity(handle, &registration.host_key_fingerprint)?
            .map(|(state, _)| state),
    )
}

fn original_worker_state_for_identity(
    handle: &ExecutionHandleV1,
    expected_host_key_fingerprint: &str,
) -> anyhow::Result<Option<(ExecutionLifecycleV1, u64)>> {
    let worker_id = &handle.target.target_id;
    let registration = crate::persistence::remote_workers::get(worker_id)?
        .ok_or_else(|| anyhow::anyhow!("Original worker is no longer enrolled"))?;
    let private_runs = crate::persistence::remote_private_file_executions::load_for_worker(
        &crate::persistence::state_root(),
        worker_id,
    )?;
    anyhow::ensure!(
        !private_runs
            .iter()
            .any(|run| run.execution_id == handle.execution_id),
        "Private-file execution must use grant-aware reconciliation"
    );
    let config = SshWorkerConfig::from_registration(&registration)?;
    anyhow::ensure!(
        !expected_host_key_fingerprint.is_empty()
            && config.verified_host_key_fingerprint == expected_host_key_fingerprint,
        "Original worker SSH identity changed since dispatch"
    );
    // A health-only connection does not replay Start or any unrelated request.
    let mut client = RemoteWorkerClient::connect_for_probe(&config)?;
    let mut worker_handle = handle.clone();
    worker_handle.target = ExecutionTarget::local();
    let mut validator = EventStreamValidator::default();
    let mut after = 0;
    let mut lifecycle = None;
    let mut complete = false;
    // Continue from the last validated sequence, with an explicit bound. A
    // full final page at the bound is ambiguous and must remain recoverable.
    for _ in 0..512 {
        let page = EventPageRequestV1::new(after, 128)?;
        let response = client.request(
            EnvelopeKindV1::Subscribe,
            &handle.execution_id,
            serde_json::json!({"handle": worker_handle, "page": page}),
        )?;
        let events: Vec<ExecutionEventV1> = serde_json::from_value(response.payload)?;
        anyhow::ensure!(
            events.len() <= usize::from(page.max_events),
            "Worker event page exceeded its limit"
        );
        for event in &events {
            anyhow::ensure!(
                event.execution_id == handle.execution_id && event.sequence > after,
                "Worker returned an event from another execution or page"
            );
            validator.accept(event)?;
            after = event.sequence;
            if let ExecutionEventKindV1::Lifecycle { state } = &event.event {
                lifecycle = Some(*state);
            }
        }
        if events.len() < usize::from(page.max_events) {
            complete = true;
            break;
        }
    }
    anyhow::ensure!(
        complete,
        "Worker event history exceeded the bounded recovery window; reconnect or use result reconciliation"
    );
    Ok(lifecycle.map(|state| (state, after)))
}

fn describe(state: ExecutionLifecycleV1) -> &'static str {
    use ExecutionLifecycleV1::*;
    match state {
        Succeeded => "The original worker reported success. The result still needs reconciliation.",
        Failed => "The original worker reported failure. The result still needs reconciliation.",
        Cancelled => {
            "The original worker reported cancellation. Cancelled work stays fenced for operator reconciliation."
        }
        Interrupted => {
            "The original worker reported interruption. Reconcile the missing result before retry; the child stays fenced."
        }
        Queued
        | Preparing
        | WaitingForDependencyApproval
        | WaitingForRuntime
        | Running
        | Collecting => "The original worker reported a nonterminal state.",
    }
}
