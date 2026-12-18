use super::{ToolResponse, check_handoff::record_check_outcome, stage_out_diagnostic};
use crate::execution::{errors::ExecutionError, session::ExecutionOutput};

pub(super) fn tool_response(
    command: &str,
    output: Result<ExecutionOutput, ExecutionError>,
    check_handoff: Option<&crate::harness::execution_security::ImplementationCheckHandoffBuffer>,
) -> ToolResponse {
    match output {
        Ok(output) => {
            let repeated_failure =
                check_handoff.and_then(|handoff| record_check_outcome(handoff, command, &output));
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
            if let Some(handoff) = check_handoff {
                crate::harness::execution_security::record_implementation_stage_out_archive_outcome(
                    handoff,
                    command,
                    stage_out_diagnostic::is_stage_out_archive_limit_failure(&error),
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
