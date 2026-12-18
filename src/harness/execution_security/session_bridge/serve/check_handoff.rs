use super::super::{SessionBinding, ToolResponse};

pub(super) fn preflight_tool_request(
    request: &super::super::ToolRequest,
    binding: &SessionBinding,
    check_handoff: Option<&crate::harness::execution_security::ImplementationCheckHandoffBuffer>,
) -> anyhow::Result<Option<ToolResponse>> {
    super::verify_binding(
        &request.session_id,
        &request.capability_id,
        &request.task_id,
        &request.workspace_id,
        &request.access,
        binding,
    )
    .map_err(|_| {
        anyhow::anyhow!("Execution tool request does not match its application-owned session")
    })?;
    let blocked = if request.access == "implementation"
        && let Some(handoff) = check_handoff
    {
        crate::harness::execution_security::check_implementation_focused_test(
            handoff,
            &request.command,
            request.diagnostic_strategy.as_deref(),
        )
    } else {
        None
    };
    Ok(blocked.map(|stdout| ToolResponse {
        stdout,
        stderr: String::new(),
        exit_code: None,
        is_error: true,
    }))
}

pub(super) fn record_check_outcome(
    handoff: &crate::harness::execution_security::ImplementationCheckHandoffBuffer,
    command: &str,
    output: &crate::execution::session::ExecutionOutput,
) -> Option<String> {
    let result = &output.result;
    crate::harness::execution_security::record_implementation_stage_out_archive_outcome(
        handoff,
        command,
        result
            .failure
            .as_ref()
            .is_some_and(super::stage_out_diagnostic::is_stage_out_archive_limit_failure),
    );
    if result.exit_code == Some(0)
        && result.signal.is_none()
        && result.failure.is_none()
        && !result.timed_out
        && !result.cancelled
    {
        crate::harness::execution_security::record_implementation_source_inspection(
            handoff, command,
        );
        crate::harness::execution_security::record_implementation_focused_check(
            handoff,
            command,
            &output.stdout,
            &output.stderr,
        );
        return None;
    }
    let failed_command = result.unsuccessful_command_exit().is_some();
    if failed_command {
        crate::harness::execution_security::record_implementation_failed_focused_test(
            handoff,
            command,
            &output.stdout,
            &output.stderr,
        )
    } else {
        None
    }
}
