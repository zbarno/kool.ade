use crate::execution::session::ExecutionSession;

pub(super) fn prepare_remote_dependency(
    session: &ExecutionSession,
    resource_bridge: Option<&crate::harness::resource_bridge::ResourceBridge>,
    need: crate::harness::DependencyNeed,
) -> anyhow::Result<super::super::DependencyRelayStartResponse> {
    let relay = session
        .relay_dependency_request(need)
        .map_err(|error| anyhow::anyhow!(error.message))?;
    let prepared_result = (|| {
        resource_bridge
            .ok_or_else(|| anyhow::anyhow!("Remote resource broker is unavailable"))?
            .bind_remote_execution(
                relay.worker_id.clone(),
                relay.execution_id.clone(),
                relay.task_id.clone(),
                relay.authorization_generation.clone(),
                session.authorization_verifier()?,
            )?
            .prepare(relay.clone())
    })();
    let (outcome, broker_response) = match prepared_result {
        Ok(prepared) => (prepared.relay_response, prepared.broker_response),
        Err(_) => (
            relay_response(
                &relay,
                crate::execution::remote::dependency::DependencyRelayOutcomeV1::Failed,
                None,
            ),
            serde_json::json!({
                "status": "error",
                "summary": "The controller resource broker could not prepare this remote dependency."
            }),
        ),
    };
    session
        .relay_dependency_decision(outcome)
        .map_err(|error| anyhow::anyhow!(error.message))?;
    Ok(super::super::DependencyRelayStartResponse {
        request: relay,
        broker_response,
    })
}

fn relay_response(
    request: &crate::execution::remote::dependency::DependencyRelayRequestV1,
    outcome: crate::execution::remote::dependency::DependencyRelayOutcomeV1,
    dependency_request_id: Option<String>,
) -> crate::execution::remote::dependency::DependencyRelayResponseV1 {
    crate::execution::remote::dependency::DependencyRelayResponseV1 {
        request_id: request.request_id.clone(),
        worker_id: request.worker_id.clone(),
        execution_id: request.execution_id.clone(),
        task_id: request.task_id.clone(),
        workspace: request.workspace.clone(),
        authorization_generation: request.authorization_generation.clone(),
        cancellation_generation: request.cancellation_generation,
        outcome,
        dependency_request_id,
    }
}
