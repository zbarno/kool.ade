use super::*;

#[tokio::test]
async fn expired_deadline_prevents_first_start() {
    let calls = Arc::new(AtomicUsize::new(0));
    let op_calls = calls.clone();
    let result = start_with_local_capacity_retry(
        100,
        1_000,
        || Ok(()),
        || false,
        || false,
        || 100,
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
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn deadline_elapsed_in_preflight_prevents_retry_start() {
    let calls = Arc::new(AtomicUsize::new(0));
    let preflight_calls = Arc::new(AtomicUsize::new(0));
    let op_calls = calls.clone();
    let preflight_op_calls = preflight_calls.clone();
    let clock = Arc::new(std::sync::atomic::AtomicU64::new(100));
    let clock_for_preflight = clock.clone();
    let deadline = 10_000;
    let result = start_with_local_capacity_retry(
        deadline,
        deadline,
        || Ok(()),
        || false,
        move || {
            preflight_op_calls.fetch_add(1, Ordering::SeqCst);
            clock_for_preflight.store(deadline, Ordering::SeqCst);
            false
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
    assert_eq!(preflight_calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn deadline_elapsed_in_reauthorization_prevents_preflight() {
    let calls = Arc::new(AtomicUsize::new(0));
    let authorizations = Arc::new(AtomicUsize::new(0));
    let preflight_calls = Arc::new(AtomicUsize::new(0));
    let op_calls = calls.clone();
    let auth_calls = authorizations.clone();
    let preflight_op_calls = preflight_calls.clone();
    let clock = Arc::new(std::sync::atomic::AtomicU64::new(100));
    let clock_for_auth = clock.clone();
    let deadline = 10_000;
    let result = start_with_local_capacity_retry(
        deadline,
        deadline,
        move || {
            if auth_calls.fetch_add(1, Ordering::SeqCst) > 0 {
                clock_for_auth.store(deadline, Ordering::SeqCst);
            }
            Ok(())
        },
        || false,
        move || {
            preflight_op_calls.fetch_add(1, Ordering::SeqCst);
            false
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
    assert_eq!(preflight_calls.load(Ordering::SeqCst), 0);
}
