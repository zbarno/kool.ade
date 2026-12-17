use super::*;
use std::time::Instant;

#[path = "tests/check_handoff.rs"]
mod check_handoff;

fn capacity_rejection() -> crate::execution::errors::ExecutionError {
    crate::execution::errors::ExecutionError::new(
        crate::execution::errors::ExecutionErrorKind::EnvironmentUnavailable,
        crate::execution::errors::LOCAL_START_CAPACITY_REJECTION,
        true,
    )
}

#[test]
fn local_capacity_retry_succeeds_without_extending_command_budget() {
    let cancel = AtomicBool::new(false);
    let start = Instant::now();
    let deadline = start + Duration::from_millis(100);
    let calls = std::cell::Cell::new(0);
    let clock_calls = std::cell::Cell::new(0);
    let mut budgets = Vec::new();
    let result = retry_until_deadline(
        deadline,
        &cancel,
        || {
            let elapsed = Duration::from_millis(clock_calls.get() as u64 * 40);
            clock_calls.set(clock_calls.get() + 1);
            start + elapsed
        },
        |_| {},
        |remaining| {
            budgets.push(remaining);
            let call = calls.get();
            calls.set(call + 1);
            if call < 1 {
                Err::<&str, _>(capacity_rejection())
            } else {
                Ok("started")
            }
        },
    );

    assert_eq!(result.unwrap(), "started");
    assert_eq!(
        budgets,
        [Duration::from_millis(100), Duration::from_millis(20)]
    );
}

#[test]
fn local_capacity_retry_returns_terminal_errors_without_replaying() {
    let cancel = AtomicBool::new(false);
    let calls = std::cell::Cell::new(0);
    let result = retry_until_deadline(
        Instant::now() + Duration::from_secs(1),
        &cancel,
        Instant::now,
        |_| {},
        |_| {
            calls.set(calls.get() + 1);
            Err::<(), _>(crate::execution::errors::ExecutionError::new(
                crate::execution::errors::ExecutionErrorKind::PolicyDenied,
                "policy rejected command",
                false,
            ))
        },
    );

    assert_eq!(calls.get(), 1);
    assert_eq!(
        result.unwrap_err().kind,
        crate::execution::errors::ExecutionErrorKind::PolicyDenied
    );
}

#[test]
fn local_capacity_retry_observes_cancellation_after_rejection() {
    let cancel = AtomicBool::new(false);
    let calls = std::cell::Cell::new(0);
    let result = retry_until_deadline(
        Instant::now() + Duration::from_secs(1),
        &cancel,
        Instant::now,
        |_| {},
        |_| {
            calls.set(calls.get() + 1);
            cancel.store(true, Ordering::Release);
            Err::<(), _>(capacity_rejection())
        },
    );

    assert_eq!(calls.get(), 1);
    assert_eq!(
        result.unwrap_err().kind,
        crate::execution::errors::ExecutionErrorKind::Cancelled
    );
}

#[test]
fn local_capacity_retry_stops_when_original_budget_is_exhausted() {
    let cancel = AtomicBool::new(false);
    let start = Instant::now();
    let deadline = start + Duration::from_millis(50);
    let clock_calls = std::cell::Cell::new(0);
    let calls = std::cell::Cell::new(0);
    let result = retry_until_deadline(
        deadline,
        &cancel,
        || {
            let call = clock_calls.get();
            clock_calls.set(call + 1);
            start + Duration::from_millis(if call == 0 { 0 } else { 60 })
        },
        |_| {},
        |_| {
            calls.set(calls.get() + 1);
            Err::<(), _>(capacity_rejection())
        },
    );

    assert_eq!(calls.get(), 1);
    assert_eq!(
        result.unwrap_err().kind,
        crate::execution::errors::ExecutionErrorKind::DeadlineExceeded
    );
}

#[test]
fn application_session_rejects_tool_requests_with_any_mismatched_binding() {
    let binding = SessionBinding {
        session_id: "11111111-1111-4111-8111-111111111111".into(),
        capability_id: "22222222-2222-4222-8222-222222222222".into(),
        task_id: "33333333-3333-4333-8333-333333333333".into(),
        workspace_id: format!(
            "{}:{}:{}",
            "44444444-4444-4444-8444-444444444444",
            "33333333-3333-4333-8333-333333333333",
            "a".repeat(40)
        ),
        access: "implementation".into(),
        target_id: "local".into(),
        target_arch: Some("x86_64".into()),
    };
    let parts = || {
        (
            binding.session_id.as_str(),
            binding.capability_id.as_str(),
            binding.task_id.as_str(),
            binding.workspace_id.as_str(),
            binding.access.as_str(),
        )
    };
    assert!(
        verify_binding(
            parts().0,
            parts().1,
            parts().2,
            parts().3,
            parts().4,
            &binding
        )
        .is_ok()
    );

    for field in ["session", "capability", "task", "workspace", "access"] {
        let (session, capability, task, workspace, access) = parts();
        let (session, capability, task, workspace, access) = match field {
            "session" => (
                "55555555-5555-4555-8555-555555555555",
                capability,
                task,
                workspace,
                access,
            ),
            "capability" => (
                session,
                "55555555-5555-4555-8555-555555555555",
                task,
                workspace,
                access,
            ),
            "task" => (
                session,
                capability,
                "55555555-5555-4555-8555-555555555555",
                workspace,
                access,
            ),
            "workspace" => (session, capability, task, "mismatched-workspace", access),
            "access" => (session, capability, task, workspace, "read_only"),
            _ => unreachable!(),
        };
        assert!(
            verify_binding(session, capability, task, workspace, access, &binding).is_err(),
            "mismatched {field} must fail closed"
        );
    }
}
