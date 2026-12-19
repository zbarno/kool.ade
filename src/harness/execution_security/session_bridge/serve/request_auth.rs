use super::{BridgeRequest, MESSAGE_LIMIT, SessionBinding};

pub(super) fn clear_retry_for_authenticated_non_tool(
    request_bytes: usize,
    request: &BridgeRequest,
    binding: &SessionBinding,
    check_handoff: Option<&crate::harness::execution_security::ImplementationCheckHandoffBuffer>,
) -> anyhow::Result<()> {
    verify_request_binding(request, binding)?;
    if request_bytes > MESSAGE_LIMIT
        || matches!(
            request,
            BridgeRequest::Tool(_) | BridgeRequest::RetryExpiry(_)
        )
    {
        return Ok(());
    }
    if let Some(handoff) = check_handoff {
        crate::harness::execution_security::clear_implementation_changed_source_retry_for_session(
            handoff,
            &binding.session_id,
        );
    }
    Ok(())
}

fn verify_request_binding(request: &BridgeRequest, binding: &SessionBinding) -> anyhow::Result<()> {
    let (session_id, capability_id, task_id, workspace_id, access) = match request {
        BridgeRequest::RetryExpiry(request) => (
            &request.session_id,
            &request.capability_id,
            &request.task_id,
            &request.workspace_id,
            &request.access,
        ),
        BridgeRequest::PlannerReference(request) => (
            &request.session_id,
            &request.capability_id,
            &request.task_id,
            &request.workspace_id,
            &request.access,
        ),
        BridgeRequest::CacheStage(request) => (
            &request.session_id,
            &request.capability_id,
            &request.task_id,
            &request.workspace_id,
            &request.access,
        ),
        BridgeRequest::DependencyStart(request) => (
            &request.session_id,
            &request.capability_id,
            &request.task_id,
            &request.workspace_id,
            &request.access,
        ),
        BridgeRequest::Tool(request) => (
            &request.session_id,
            &request.capability_id,
            &request.task_id,
            &request.workspace_id,
            &request.access,
        ),
    };
    super::verify_binding(
        session_id,
        capability_id,
        task_id,
        workspace_id,
        access,
        binding,
    )
}
