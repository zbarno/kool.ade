use super::super::Runner;
use std::{path::Path, time::Duration};

pub(super) fn connect_verification_session(
    runner: &Runner,
    workspace: crate::execution::contract::WorkspaceRef,
    cwd: &Path,
    profile: crate::execution::docker::images::RuntimeProfile,
    destination_sha: Option<String>,
) -> anyhow::Result<crate::execution::session::ExecutionSession> {
    const MAX_ATTEMPTS: usize = 3;
    for attempt in 1..=MAX_ATTEMPTS {
        runner.remaining()?;
        match crate::execution::session::ExecutionSession::connect_local_with_destination_sha_and_authorization(
            workspace.clone(),
            cwd,
            crate::execution::contract::ExecutionModeV1::Verification,
            profile,
            crate::execution::contract::ResourceBudgetV1 {
                cpu_millis: 4_000,
                memory_bytes: 4 * 1024 * 1024 * 1024,
                process_count: 256,
                temporary_disk_bytes: 4 * 1024 * 1024 * 1024,
                output_bytes: 8 * 1024 * 1024,
            },
            destination_sha.clone(),
            runner.authorization_verifier.clone(),
        ) {
            Ok(session) => return Ok(session),
            Err(error) if retryable_prelaunch(&error) && attempt < MAX_ATTEMPTS => {
                runner.remaining()?;
                runner.update("Retrying transient Docker verification setup failure…");
                std::thread::sleep(runner.remaining()?.min(Duration::from_millis(250)));
            }
            // This returns before a command session exists, so the command did not start.
            Err(error) => return Err(anyhow::Error::new(error)),
        }
    }
    unreachable!("bounded pre-launch retry loop always returns")
}

pub(super) fn retryable_prelaunch(error: &crate::execution::errors::ExecutionError) -> bool {
    error.retryable
        && matches!(
            error.kind,
            crate::execution::errors::ExecutionErrorKind::EnvironmentUnavailable
                | crate::execution::errors::ExecutionErrorKind::WorkerDisconnected
        )
}

pub(super) fn prelaunch_failure(error: impl std::fmt::Display) -> anyhow::Error {
    anyhow::Error::new(super::super::super::VerificationPrelaunchFailure::new(
        error,
    ))
}
