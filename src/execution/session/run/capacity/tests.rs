use super::*;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

#[path = "tests/deadline.rs"]
mod deadline;

fn capacity_error() -> ExecutionError {
    ExecutionError::new(
        ExecutionErrorKind::EnvironmentUnavailable,
        crate::execution::errors::LOCAL_START_CAPACITY_REJECTION,
        true,
    )
}

fn handle() -> ExecutionHandleV1 {
    ExecutionHandleV1 {
        execution_id: "execution-1".into(),
        task_id: "task-1".into(),
        target: crate::execution::contract::ExecutionTarget::local(),
        request_sequence: 1,
    }
}

fn deadline_after(duration: std::time::Duration) -> u64 {
    super::super::now_unix_ms().saturating_add(duration.as_millis() as u64)
}

fn clock_now() -> u64 {
    super::super::now_unix_ms()
}

#[tokio::test]
async fn typed_capacity_rejection_retries_and_succeeds() {
    assert!(capacity_error().is_retryable_local_capacity_rejection());
    let calls = Arc::new(AtomicUsize::new(0));
    let op_calls = calls.clone();
    let result = start_with_local_capacity_retry(
        deadline_after(std::time::Duration::from_secs(3)),
        deadline_after(std::time::Duration::from_secs(3)),
        || Ok(()),
        || false,
        || host_capacity_is_insufficient(1, 1),
        clock_now,
        move || {
            let attempt = op_calls.fetch_add(1, Ordering::SeqCst);
            Box::pin(async move {
                if attempt == 0 {
                    Err(capacity_error())
                } else {
                    Ok(handle())
                }
            })
        },
    )
    .await;
    assert_eq!(result.unwrap(), handle());
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn ambiguous_failure_is_returned_without_replay() {
    let calls = Arc::new(AtomicUsize::new(0));
    let op_calls = calls.clone();
    let expected = ExecutionError::new(ExecutionErrorKind::WorkerDisconnected, "offline", true);
    let failure = expected.clone();
    let result = start_with_local_capacity_retry(
        deadline_after(std::time::Duration::from_secs(3)),
        deadline_after(std::time::Duration::from_secs(3)),
        || Ok(()),
        || false,
        || host_capacity_is_insufficient(1, 1),
        clock_now,
        move || {
            op_calls.fetch_add(1, Ordering::SeqCst);
            let failure = failure.clone();
            Box::pin(async move { Err(failure) })
        },
    )
    .await;
    assert_eq!(result.unwrap_err(), expected);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn cancellation_after_capacity_rejection_prevents_replay() {
    let calls = Arc::new(AtomicUsize::new(0));
    let cancellation = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let op_calls = calls.clone();
    let cancelled = cancellation.clone();
    let cancel_from_start = cancellation.clone();
    let result = start_with_local_capacity_retry(
        deadline_after(std::time::Duration::from_secs(3)),
        deadline_after(std::time::Duration::from_secs(3)),
        || Ok(()),
        move || cancelled.load(Ordering::SeqCst),
        || host_capacity_is_insufficient(1, 1),
        clock_now,
        move || {
            op_calls.fetch_add(1, Ordering::SeqCst);
            let cancellation = cancel_from_start.clone();
            Box::pin(async move {
                cancellation.store(true, Ordering::SeqCst);
                Err(capacity_error())
            })
        },
    )
    .await;
    assert_eq!(result.unwrap_err().kind, ExecutionErrorKind::Cancelled);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn denied_reauthorization_after_rejection_prevents_replay() {
    let calls = Arc::new(AtomicUsize::new(0));
    let authorizations = Arc::new(AtomicUsize::new(0));
    let op_calls = calls.clone();
    let auth_calls = authorizations.clone();
    let result = start_with_local_capacity_retry(
        deadline_after(std::time::Duration::from_secs(3)),
        deadline_after(std::time::Duration::from_secs(3)),
        move || {
            if auth_calls.fetch_add(1, Ordering::SeqCst) == 0 {
                Ok(())
            } else {
                Err(ExecutionError::new(
                    ExecutionErrorKind::PolicyDenied,
                    "authorization revoked",
                    false,
                ))
            }
        },
        || false,
        || false,
        clock_now,
        move || {
            op_calls.fetch_add(1, Ordering::SeqCst);
            Box::pin(async { Err(capacity_error()) })
        },
    )
    .await;
    assert_eq!(result.unwrap_err().message, "authorization revoked");
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn known_cpu_or_memory_shortfall_skips_retry_start() {
    for (cpu, memory, requested_cpu, requested_memory) in
        [(Some(0), Some(100), 1, 1), (Some(1), Some(0), 1, 1)]
    {
        assert!(capacity_is_insufficient(
            cpu,
            memory,
            requested_cpu,
            requested_memory
        ));
        let calls = Arc::new(AtomicUsize::new(0));
        let preflight_calls = Arc::new(AtomicUsize::new(0));
        let op_calls = calls.clone();
        let preflight_op_calls = preflight_calls.clone();
        let deadline = 10_000;
        let clock = Arc::new(std::sync::atomic::AtomicU64::new(1_000));
        let clock_for_test = clock.clone();
        let result = start_with_local_capacity_retry(
            deadline,
            deadline,
            || Ok(()),
            || false,
            move || {
                preflight_op_calls.fetch_add(1, Ordering::SeqCst);
                clock_for_test.store(deadline, Ordering::SeqCst);
                capacity_is_insufficient(cpu, memory, requested_cpu, requested_memory)
            },
            move || clock.load(Ordering::SeqCst),
            move || {
                op_calls.fetch_add(1, Ordering::SeqCst);
                Box::pin(async { Err(capacity_error()) })
            },
        )
        .await;
        assert_eq!(
            result.unwrap_err().kind,
            ExecutionErrorKind::DeadlineExceeded
        );
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(preflight_calls.load(Ordering::SeqCst) > 0);
    }
}

#[tokio::test]
async fn terminal_capacity_rejections_are_not_retried() {
    let error = ExecutionError::new(
        ExecutionErrorKind::EnvironmentUnavailable,
        crate::execution::errors::LOCAL_START_CAPACITY_REJECTION,
        false,
    );
    let calls = Arc::new(AtomicUsize::new(0));
    let op_calls = calls.clone();
    let expected = error.clone();
    let result = start_with_local_capacity_retry(
        deadline_after(std::time::Duration::from_secs(1)),
        deadline_after(std::time::Duration::from_secs(1)),
        || Ok(()),
        || false,
        || false,
        clock_now,
        move || {
            op_calls.fetch_add(1, Ordering::SeqCst);
            let error = error.clone();
            Box::pin(async move { Err(error) })
        },
    )
    .await;
    assert_eq!(result.unwrap_err(), expected);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}
