#[cfg(test)]
use super::check_handoff::record_check_outcome;
use super::check_handoff::record_check_outcome_for_session;
use super::{ToolResponse, stage_out_diagnostic};
use crate::execution::{errors::ExecutionError, session::ExecutionOutput};

#[cfg(test)]
pub(super) fn tool_response(
    command: &str,
    strategy_digest: Option<[u8; 32]>,
    output: Result<ExecutionOutput, ExecutionError>,
    check_handoff: Option<&crate::harness::execution_security::ImplementationCheckHandoffBuffer>,
) -> ToolResponse {
    tool_response_inner(command, strategy_digest, output, None, check_handoff)
}

pub(super) fn tool_response_for_session(
    command: &str,
    strategy_digest: Option<[u8; 32]>,
    output: Result<ExecutionOutput, ExecutionError>,
    session: &crate::execution::session::ExecutionSession,
    binding: &super::super::SessionBinding,
    check_handoff: Option<&crate::harness::execution_security::ImplementationCheckHandoffBuffer>,
) -> ToolResponse {
    tool_response_inner(
        command,
        strategy_digest,
        output,
        Some((session, binding)),
        check_handoff,
    )
}

fn tool_response_inner(
    command: &str,
    strategy_digest: Option<[u8; 32]>,
    output: Result<ExecutionOutput, ExecutionError>,
    context: Option<(
        &crate::execution::session::ExecutionSession,
        &super::super::SessionBinding,
    )>,
    check_handoff: Option<&crate::harness::execution_security::ImplementationCheckHandoffBuffer>,
) -> ToolResponse {
    match output {
        Ok(output) => {
            let repeated_failure = check_handoff.and_then(|handoff| {
                let successful_check = super::retryguard::is_exact_tests_check(command)
                    && super::retryguard::is_clean_success(&output);
                let verified = context
                    .filter(|(_, binding)| {
                        crate::harness::execution_security::implementation_retry_session_is_active(
                            handoff,
                            &binding.session_id,
                        )
                    })
                    .and_then(|(session, binding)| {
                        super::retryguard::load_verified_outcome(
                            session,
                            binding,
                            command,
                            &output,
                            successful_check,
                        )
                    });
                if let Some((_, binding)) = context {
                    record_check_outcome_for_session(
                        handoff,
                        command,
                        &output,
                        strategy_digest,
                        verified.as_ref(),
                        &binding.session_id,
                    )
                } else {
                    #[cfg(test)]
                    {
                        record_check_outcome(
                            handoff,
                            command,
                            &output,
                            strategy_digest,
                            verified.as_ref(),
                        )
                    }
                    #[cfg(not(test))]
                    {
                        None
                    }
                }
            });
            let mut stdout = stage_out_diagnostic::add_stage_out_diagnostic(
                output.stdout,
                output.result.failure.as_ref(),
            );
            if let Some(guidance) = repeated_failure {
                if !stdout.is_empty() {
                    stdout.push('\n');
                }
                stdout.push_str(&guidance);
            }
            ToolResponse {
                stdout,
                stderr: output.stderr,
                exit_code: output.result.exit_code,
                is_error: output.result.exit_code != Some(0)
                    || output.result.failure.is_some()
                    || output.result.timed_out
                    || output.result.cancelled,
            }
        }
        Err(error) => {
            if let (Some(handoff), Some((_, binding))) = (check_handoff, context) {
                crate::harness::execution_security::record_implementation_stage_out_archive_outcome_for_session(
                    handoff,
                    command,
                    stage_out_diagnostic::is_stage_out_archive_limit_failure(&error),
                    &binding.session_id,
                );
            }
            ToolResponse {
                stdout: stage_out_diagnostic::add_stage_out_diagnostic(String::new(), Some(&error)),
                stderr: error.message,
                exit_code: None,
                is_error: true,
            }
        }
    }
}
