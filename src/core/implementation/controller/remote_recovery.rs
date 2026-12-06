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
    error: &mut ClaimError,
) {
    if let ClaimError::UnresolvedRemote {
        handle,
        observation,
        workflow_child,
    } = error
    {
        let result = original_worker_state(handle);
        *observation = Some(match &result {
            Ok(Some(state)) => describe(*state),
            Ok(None) => "The original worker returned no execution events.",
            Err(_) => "The original worker could not verify the execution state.",
        });
        if let Some(scope) = workflow_child
            && let Ok(execution) = uuid::Uuid::parse_str(&handle.execution_id)
            && crate::core::executable_workflow::feature::group::observe_remote_recovery(
                store,
                scope,
                execution,
                result.ok().flatten(),
            )
            .is_err()
        {
            *observation =
                Some("The remote recovery observation could not be saved in workflow history.");
        }
    }
}

pub(crate) fn original_worker_state(
    handle: &ExecutionHandleV1,
) -> anyhow::Result<Option<ExecutionLifecycleV1>> {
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
    // A health-only connection does not replay Start or any unrelated request.
    let mut client = RemoteWorkerClient::connect_for_probe(&config)?;
    let mut worker_handle = handle.clone();
    worker_handle.target = ExecutionTarget::local();
    let mut validator = EventStreamValidator::default();
    let mut after = 0;
    let mut lifecycle = None;
    for _ in 0..4 {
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
            break;
        }
    }
    Ok(lifecycle)
}

fn describe(state: ExecutionLifecycleV1) -> &'static str {
    use ExecutionLifecycleV1::*;
    match state {
        Succeeded => "The original worker reported success. The result still needs reconciliation.",
        Failed => "The original worker reported failure. The result still needs reconciliation.",
        Cancelled => {
            "The original worker reported cancellation. The result still needs reconciliation."
        }
        Interrupted => {
            "The original worker reported interruption. The result still needs reconciliation."
        }
        Queued
        | Preparing
        | WaitingForDependencyApproval
        | WaitingForRuntime
        | Running
        | Collecting => "The original worker reported a nonterminal state.",
    }
}
