use std::{
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

const CAPACITY_RETRY_INTERVAL: Duration = Duration::from_millis(250);

pub(super) fn run_tool_command_with_capacity_retry(
    session: &crate::execution::session::ExecutionSession,
    command: &str,
    timeout: Duration,
    cancel: &AtomicBool,
) -> Result<crate::execution::session::ExecutionOutput, crate::execution::errors::ExecutionError> {
    let deadline = Instant::now() + timeout;
    retry_until_deadline(deadline, cancel, Instant::now, thread::sleep, |remaining| {
        session.run_tool_command(command, remaining)
    })
}

pub(super) fn retry_until_deadline<T>(
    deadline: Instant,
    cancel: &AtomicBool,
    mut now: impl FnMut() -> Instant,
    mut wait: impl FnMut(Duration),
    mut run: impl FnMut(Duration) -> Result<T, crate::execution::errors::ExecutionError>,
) -> Result<T, crate::execution::errors::ExecutionError> {
    use crate::execution::errors::{ExecutionError, ExecutionErrorKind};

    loop {
        if cancel.load(Ordering::Acquire) {
            return Err(ExecutionError::new(
                ExecutionErrorKind::Cancelled,
                "Execution cancelled before tool command started",
                false,
            ));
        }
        let remaining = deadline.saturating_duration_since(now());
        if remaining.is_zero() {
            return Err(ExecutionError::new(
                ExecutionErrorKind::DeadlineExceeded,
                "Tool command deadline exceeded before command started",
                false,
            ));
        }
        match run(remaining) {
            Err(error) if error.is_retryable_local_capacity_rejection() => {
                if cancel.load(Ordering::Acquire) {
                    return Err(ExecutionError::new(
                        ExecutionErrorKind::Cancelled,
                        "Execution cancelled before tool command started",
                        false,
                    ));
                }
                let remaining = deadline.saturating_duration_since(now());
                if remaining.is_zero() {
                    return Err(ExecutionError::new(
                        ExecutionErrorKind::DeadlineExceeded,
                        "Tool command deadline exceeded before command started",
                        false,
                    ));
                }
                wait(remaining.min(CAPACITY_RETRY_INTERVAL));
            }
            result => return result,
        }
    }
}
