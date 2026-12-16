use crate::execution::{
    backend::{BackendFuture, ExecutionHandleV1},
    errors::{ExecutionError, ExecutionErrorKind},
};

const MAX_RETRY_WINDOW: std::time::Duration = std::time::Duration::from_secs(120);
const INITIAL_RETRY_DELAY: std::time::Duration = std::time::Duration::from_millis(250);
const MAX_RETRY_DELAY: std::time::Duration = std::time::Duration::from_secs(4);
const CANCELLATION_POLL: std::time::Duration = std::time::Duration::from_millis(25);

pub(super) async fn start_with_local_capacity_retry<
    'a,
    Authorize,
    Cancel,
    Preflight,
    Clock,
    Start,
>(
    request_deadline_unix_ms: u64,
    lease_expiry_unix_ms: u64,
    mut authorize: Authorize,
    mut cancelled: Cancel,
    mut preflight: Preflight,
    mut now_unix_ms: Clock,
    mut start: Start,
) -> Result<ExecutionHandleV1, ExecutionError>
where
    Authorize: FnMut() -> Result<(), ExecutionError>,
    Cancel: FnMut() -> bool,
    Preflight: FnMut() -> bool,
    Clock: FnMut() -> u64,
    Start: FnMut() -> BackendFuture<'a, ExecutionHandleV1>,
{
    let unix_deadline = request_deadline_unix_ms.min(lease_expiry_unix_ms);
    authorize()?;
    if cancelled() {
        return Err(super::cancelled_error());
    }
    if now_unix_ms() >= unix_deadline {
        return Err(deadline_error());
    }
    match start().await {
        Err(error) if error.is_retryable_local_capacity_rejection() => {}
        result => return result,
    }

    let retry_deadline = (tokio::time::Instant::now()
        + std::time::Duration::from_millis(unix_deadline.saturating_sub(now_unix_ms())))
    .min(tokio::time::Instant::now() + MAX_RETRY_WINDOW);
    let mut delay = INITIAL_RETRY_DELAY;

    loop {
        if cancelled() {
            return Err(super::cancelled_error());
        }
        let now = tokio::time::Instant::now();
        if now >= retry_deadline || now_unix_ms() >= unix_deadline {
            return Err(deadline_error());
        }

        let wait_until = (now + delay).min(retry_deadline);
        while tokio::time::Instant::now() < wait_until {
            if cancelled() {
                return Err(super::cancelled_error());
            }
            tokio::time::sleep(
                CANCELLATION_POLL
                    .min(wait_until.saturating_duration_since(tokio::time::Instant::now())),
            )
            .await;
        }

        authorize()?;
        if cancelled() {
            return Err(super::cancelled_error());
        }
        if tokio::time::Instant::now() >= retry_deadline || now_unix_ms() >= unix_deadline {
            return Err(deadline_error());
        }
        let host_capacity_insufficient = preflight();
        authorize()?;
        if cancelled() {
            return Err(super::cancelled_error());
        }
        if tokio::time::Instant::now() >= retry_deadline || now_unix_ms() >= unix_deadline {
            return Err(deadline_error());
        }
        if host_capacity_insufficient {
            delay = (delay * 2).min(MAX_RETRY_DELAY);
            continue;
        }
        match start().await {
            Err(error) if error.is_retryable_local_capacity_rejection() => {
                delay = (delay * 2).min(MAX_RETRY_DELAY);
            }
            result => return result,
        }
    }
}

pub(super) fn host_capacity_is_insufficient(
    requested_cpu_millis: u32,
    requested_memory_bytes: u64,
) -> bool {
    let cpu = crate::execution::resources::effective_cpu_capacity_millis();
    let memory = crate::execution::resources::effective_memory_capacity_bytes();
    capacity_is_insufficient(cpu, memory, requested_cpu_millis, requested_memory_bytes)
}

fn capacity_is_insufficient(
    cpu: Option<u32>,
    memory: Option<u64>,
    requested_cpu_millis: u32,
    requested_memory_bytes: u64,
) -> bool {
    cpu.is_some_and(|available| available < requested_cpu_millis)
        || memory.is_some_and(|available| available < requested_memory_bytes)
}

fn deadline_error() -> ExecutionError {
    ExecutionError::new(
        ExecutionErrorKind::DeadlineExceeded,
        "Execution deadline elapsed before the command started",
        false,
    )
}

#[cfg(test)]
#[path = "capacity/tests.rs"]
mod tests;
