use super::*;

#[test]
fn invalid_event_stream_cancels_and_releases_the_container() {
    let backend = backend();
    backend.events.lock().unwrap()[3].sequence = 99;
    let session = session(backend.clone());
    assert!(
        session
            .run_bounded_script("true", Duration::from_secs(10))
            .is_err()
    );
    assert!(backend.cancelled.load(Ordering::Acquire));
    assert!(backend.released.load(Ordering::Acquire));
}

#[test]
fn output_over_limit_cancels_and_releases_the_container() {
    let backend = backend();
    let mut events = vec![
        event(
            1,
            ExecutionEventKindV1::Lifecycle {
                state: ExecutionLifecycleV1::Queued,
            },
        ),
        event(
            2,
            ExecutionEventKindV1::Lifecycle {
                state: ExecutionLifecycleV1::Preparing,
            },
        ),
        event(
            3,
            ExecutionEventKindV1::Lifecycle {
                state: ExecutionLifecycleV1::Running,
            },
        ),
    ];
    for sequence in 4..=21 {
        events.push(event(
            sequence,
            ExecutionEventKindV1::Stdout {
                chunk: "x".repeat(60 * 1024),
            },
        ));
    }
    events.push(event(
        22,
        ExecutionEventKindV1::Lifecycle {
            state: ExecutionLifecycleV1::Failed,
        },
    ));
    *backend.events.lock().unwrap() = events;

    let session = session(backend.clone());
    let error = session
        .run_bounded_script("yes", Duration::from_secs(10))
        .unwrap_err();
    assert_eq!(error.kind, ExecutionErrorKind::OutputLimitExceeded);
    assert!(backend.cancelled.load(Ordering::Acquire));
    assert!(backend.released.load(Ordering::Acquire));
}

#[test]
fn foreign_execution_event_fails_closed_instead_of_repolling() {
    let backend = backend();
    backend.events.lock().unwrap()[3].execution_id = "00000000-0000-4000-8000-000000000099".into();
    let error = session(backend.clone())
        .run_bounded_script("true", Duration::from_secs(10))
        .unwrap_err();
    assert_eq!(error.kind, ExecutionErrorKind::WorkerDisconnected);
    assert!(backend.cancelled.load(Ordering::Acquire));
    assert!(backend.released.load(Ordering::Acquire));
}

#[test]
fn terminal_event_must_match_the_validated_result() {
    let backend = backend();
    backend.result.lock().unwrap().exit_code = Some(1);
    let error = session(backend.clone())
        .run_bounded_script("true", Duration::from_secs(10))
        .unwrap_err();
    assert_eq!(error.kind, ExecutionErrorKind::WorkerDisconnected);
    assert!(backend.cancelled.load(Ordering::Acquire));
    assert!(backend.released.load(Ordering::Acquire));
}

#[test]
fn cancelled_terminal_event_cannot_report_a_successful_exit_code() {
    let backend = backend();
    let mut events = backend.events.lock().unwrap();
    let terminal = events.last_mut().unwrap();
    terminal.event = ExecutionEventKindV1::Lifecycle {
        state: ExecutionLifecycleV1::Cancelled,
    };
    drop(events);
    {
        let mut result = backend.result.lock().unwrap();
        result.cancelled = true;
        result.failure = Some(crate::execution::errors::ExecutionError::new(
            ExecutionErrorKind::Cancelled,
            "cancelled",
            false,
        ));
    }
    let error = session(backend.clone())
        .run_bounded_script("true", Duration::from_secs(10))
        .unwrap_err();
    assert_eq!(error.kind, ExecutionErrorKind::WorkerDisconnected);
    assert!(backend.cancelled.load(Ordering::Acquire));
    assert!(backend.released.load(Ordering::Acquire));
}

#[test]
fn workspace_preparation_obeys_the_requested_deadline() {
    let backend = backend();
    *backend.prepare_delay.lock().unwrap() = std::time::Duration::from_millis(100);
    let error = session(backend.clone())
        .run_bounded_script("true", Duration::from_millis(20))
        .unwrap_err();
    assert_eq!(error.kind, ExecutionErrorKind::DeadlineExceeded);
    assert!(!error.retryable);
    assert_eq!(
        error.message,
        "Execution deadline elapsed while preparing the workspace"
    );
    assert!(backend.request.lock().unwrap().is_none());
}

#[test]
fn post_dispatch_deadline_cancels_and_releases_without_claiming_command_started() {
    // Production boundary: the session-to-backend dispatch and collection path
    // must report post-dispatch expiry while preserving cancellation and both
    // cleanup calls. A diagnostic-helper unit test cannot prove the outer
    // lifecycle cleanup; this in-memory backend test covers that boundary.
    // External dependencies: none. Setup cost: waits until one second past the
    // request deadline in fake exec, so expiry is request-controlled with slack.
    let backend = backend();
    backend
        .expire_deadline_during_exec
        .store(true, Ordering::Release);
    let error = session(backend.clone())
        .run_bounded_script("true", std::time::Duration::from_millis(300))
        .unwrap_err();

    assert_eq!(error.kind, ExecutionErrorKind::DeadlineExceeded);
    assert!(!error.retryable);
    assert!(error.message.contains("after command dispatch"));
    assert!(error.message.contains("No stdout or stderr was captured"));
    assert!(backend.request.lock().unwrap().is_some());
    assert!(backend.cancelled.load(Ordering::Acquire));
    assert!(backend.released.load(Ordering::Acquire));
    assert!(backend.workspace_released.load(Ordering::Acquire));
}

#[test]
fn expired_workspace_lease_is_rejected_and_released_before_start() {
    let backend = backend();
    backend.expired_lease.store(true, Ordering::Release);
    let error = session(backend.clone())
        .run_bounded_script("true", Duration::from_secs(10))
        .unwrap_err();
    assert_eq!(error.kind, ExecutionErrorKind::WorkerDisconnected);
    assert!(backend.workspace_released.load(Ordering::Acquire));
    assert!(backend.request.lock().unwrap().is_none());
}

#[test]
fn dependency_approval_wait_is_forwarded_to_the_active_local_execution() {
    let backend = backend();
    let session = session(backend.clone());
    let handle = ExecutionHandleV1 {
        execution_id: execution_id(),
        task_id: session.workspace.task_id.clone(),
        target: ExecutionTarget::local(),
        request_sequence: 1,
    };
    *session.active.lock().unwrap() = Some((handle, 1));

    session.set_dependency_approval_waiting(true).unwrap();
    session.set_dependency_approval_waiting(false).unwrap();

    assert_eq!(
        *backend.lifecycle_updates.lock().unwrap(),
        vec![
            ExecutionLifecycleV1::WaitingForDependencyApproval,
            ExecutionLifecycleV1::Running,
        ]
    );
}
