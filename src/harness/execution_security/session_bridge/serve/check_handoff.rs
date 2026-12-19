use super::super::{SessionBinding, ToolResponse};
use std::io::Write;

pub(super) fn serve_retry_expiry(
    stream: &mut std::os::unix::net::UnixStream,
    request: super::super::RetryExpiryRequest,
    binding: &SessionBinding,
    check_handoff: Option<&crate::harness::execution_security::ImplementationCheckHandoffBuffer>,
) -> anyhow::Result<()> {
    super::verify_binding(
        &request.session_id,
        &request.capability_id,
        &request.task_id,
        &request.workspace_id,
        &request.access,
        binding,
    )
    .map_err(|_| anyhow::anyhow!("Retry expiry does not match its application-owned session"))?;
    anyhow::ensure!(
        request.access == "implementation",
        "Retry expiry requires implementation access"
    );
    if let Some(handoff) = check_handoff {
        crate::harness::execution_security::clear_implementation_changed_source_retry_for_session(
            handoff,
            &binding.session_id,
        );
    }
    serde_json::to_writer(
        &mut *stream,
        &ToolResponse {
            stdout: String::new(),
            stderr: String::new(),
            exit_code: Some(0),
            is_error: false,
        },
    )?;
    stream.write_all(b"\n")?;
    stream.flush()?;
    Ok(())
}

pub(super) fn preflight_tool_request(
    request: &super::super::ToolRequest,
    binding: &SessionBinding,
    check_handoff: Option<&crate::harness::execution_security::ImplementationCheckHandoffBuffer>,
) -> anyhow::Result<Option<ToolResponse>> {
    if super::verify_binding(
        &request.session_id,
        &request.capability_id,
        &request.task_id,
        &request.workspace_id,
        &request.access,
        binding,
    )
    .is_err()
    {
        anyhow::bail!("Execution tool request does not match its application-owned session");
    }
    if request.access == "implementation"
        && let Some(handoff) = check_handoff
    {
        crate::harness::execution_security::expire_implementation_changed_source_retry_for_session(
            handoff,
            &request.command,
            &request.session_id,
        );
    }
    let blocked = if request.access == "implementation"
        && let Some(handoff) = check_handoff
    {
        crate::harness::execution_security::check_implementation_focused_test_for_session(
            handoff,
            &request.command,
            request.diagnostic_strategy.as_deref(),
            &request.session_id,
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

#[cfg(test)]
pub(super) fn record_check_outcome(
    handoff: &crate::harness::execution_security::ImplementationCheckHandoffBuffer,
    command: &str,
    output: &crate::execution::session::ExecutionOutput,
    strategy_digest: Option<[u8; 32]>,
    verified: Option<&super::retryguard::VerifiedOutcome>,
) -> Option<String> {
    record_check_outcome_inner(handoff, command, output, strategy_digest, verified, None)
}

pub(super) fn record_check_outcome_for_session(
    handoff: &crate::harness::execution_security::ImplementationCheckHandoffBuffer,
    command: &str,
    output: &crate::execution::session::ExecutionOutput,
    strategy_digest: Option<[u8; 32]>,
    verified: Option<&super::retryguard::VerifiedOutcome>,
    session_id: &str,
) -> Option<String> {
    record_check_outcome_inner(
        handoff,
        command,
        output,
        strategy_digest,
        verified,
        Some(session_id),
    )
}

fn record_check_outcome_inner(
    handoff: &crate::harness::execution_security::ImplementationCheckHandoffBuffer,
    command: &str,
    output: &crate::execution::session::ExecutionOutput,
    strategy_digest: Option<[u8; 32]>,
    verified: Option<&super::retryguard::VerifiedOutcome>,
    session_id: Option<&str>,
) -> Option<String> {
    let result = &output.result;
    let stage_out_failed = result
        .failure
        .as_ref()
        .is_some_and(super::stage_out_diagnostic::is_stage_out_archive_limit_failure);
    if let Some(session_id) = session_id {
        crate::harness::execution_security::record_implementation_stage_out_archive_outcome_for_session(
            handoff, command, stage_out_failed, session_id,
        );
    } else {
        #[cfg(test)]
        {
            crate::harness::execution_security::record_implementation_stage_out_archive_outcome(
                handoff,
                command,
                stage_out_failed,
            );
        }
    }
    if result.exit_code == Some(0)
        && result.signal.is_none()
        && result.failure.is_none()
        && !result.timed_out
        && !result.cancelled
    {
        if let Some(session_id) = session_id {
            crate::harness::execution_security::record_implementation_source_inspection_for_session(
                handoff, command, session_id,
            );
            crate::harness::execution_security::record_implementation_focused_check_for_session(
                handoff,
                command,
                &output.stdout,
                &output.stderr,
                session_id,
            );
        } else {
            #[cfg(test)]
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
            }
            #[cfg(not(test))]
            {
                let _ = (handoff, command, output);
            }
        }
        if let Some(verified) = verified
            && is_exact_tests_check(command)
        {
            crate::harness::execution_security::arm_implementation_changed_source_retry(
                handoff,
                verified.source_digest,
                verified.request_sequence,
                &verified.session_id,
            );
        }
        return None;
    }
    let failed_command = result.unsuccessful_command_exit().is_some();
    if failed_command {
        if let Some(session_id) = session_id {
            crate::harness::execution_security::reconcile_implementation_focused_test_passes_for_session(
                handoff,
                command,
                &output.stdout,
                &output.stderr,
                session_id,
            );
        } else {
            #[cfg(test)]
            crate::harness::execution_security::reconcile_implementation_focused_test_passes(
                handoff,
                command,
                &output.stdout,
                &output.stderr,
            );
        }
        if let Some(verified) = verified {
            crate::harness::execution_security::record_implementation_failed_focused_test_with_source(
                handoff,
                command,
                &output.stdout,
                &output.stderr,
                crate::harness::execution_security::ImplementationFailureEvidence::validated(
                    strategy_digest,
                    verified.source_digest,
                    verified.request_sequence,
                    &verified.session_id,
                ),
            )
        } else if let Some(session_id) = session_id {
            crate::harness::execution_security::record_implementation_failed_focused_test_with_strategy_digest_for_session(
                handoff,
                command,
                &output.stdout,
                &output.stderr,
                strategy_digest,
                session_id,
            )
        } else {
            #[cfg(test)]
            {
                crate::harness::execution_security::record_implementation_failed_focused_test_with_strategy_digest(
                handoff, command, &output.stdout, &output.stderr, strategy_digest,
            )
            }
            #[cfg(not(test))]
            {
                None
            }
        }
    } else {
        None
    }
}

fn is_exact_tests_check(command: &str) -> bool {
    matches!(
        command.split(' ').collect::<Vec<_>>().as_slice(),
        ["cargo", "check", "--locked", "--offline", "--tests"]
            | [
                "cargo",
                "+1.98.1",
                "check",
                "--locked",
                "--offline",
                "--tests"
            ]
    )
}
