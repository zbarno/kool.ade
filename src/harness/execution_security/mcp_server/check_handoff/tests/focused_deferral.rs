use super::*;

#[cfg(unix)]
#[test]
fn authenticated_focused_deferral_is_typed_take_once_and_execution_scoped() {
    let workspace = format!("deferral-workspace-{}", uuid::Uuid::new_v4());
    let guard = CheckHandoffGuard::begin(&workspace);
    let buffer = guard.active.commands.clone();
    activate_changed_source_retry_session(&buffer, "session-a");
    let command = "cargo test --locked --offline --lib parser::accepts_header";
    let failure = "test parser::accepts_header ... FAILED";
    for sequence in [1, 2] {
        failure_tracker::record_failed_focused_test_with_source_for_session(
            &buffer,
            command,
            failure,
            "",
            failure_tracker::FailureEvidence::validated(
                None,
                [sequence as u8; 32],
                sequence,
                "session-a",
            ),
        );
    }
    assert!(check_before_focused_test_for_session(&buffer, command, None, "session-a").is_some());
    deactivate_changed_source_retry_session(&buffer, "session-a");
    let signal = guard.take_focused_libtest_deferral().unwrap();
    assert_ne!(signal.names_sha256, [0; 32]);
    assert!(guard.take_focused_libtest_deferral().is_none());

    let fresh = CheckHandoffGuard::begin("separate-execution");
    assert!(fresh.take_focused_libtest_deferral().is_none());
}

#[cfg(unix)]
#[test]
fn incidental_inspection_expires_retry_without_erasing_typed_deferral() {
    let buffer = Arc::new(Mutex::new(HandoffState::default()));
    activate_changed_source_retry_session(&buffer, "session-a");
    let expected = [7; 32];
    buffer
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .focused_libtest_deferral = Some(expected);

    assert!(
        check_before_focused_test_for_session(&buffer, "git diff --stat", None, "session-a")
            .is_none()
    );

    assert_eq!(
        buffer
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .focused_libtest_deferral,
        Some(expected)
    );
}

#[cfg(unix)]
#[test]
fn stale_session_check_cannot_clear_a_new_sessions_deferral_signal() {
    let buffer = Arc::new(Mutex::new(HandoffState::default()));
    activate_changed_source_retry_session(&buffer, "session-b");
    let expected = [9; 32];
    buffer
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .focused_libtest_deferral = Some(expected);

    let refusal = check_before_focused_test_for_session(
        &buffer,
        "cargo test --locked --offline --lib parser::accepts_header",
        None,
        "session-a",
    )
    .expect("a superseded session must be refused before command execution");
    assert!(refusal.contains("superseded application session"));
    assert!(refusal.contains("command was not run"));
    assert_eq!(
        buffer
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .focused_libtest_deferral,
        Some(expected)
    );
}

#[cfg(unix)]
#[test]
fn unfiltered_libtest_pass_reconciles_session_deferral_and_exact_tracked_case() {
    let buffer = Arc::new(Mutex::new(HandoffState::default()));
    activate_changed_source_retry_session(&buffer, "session-a");
    let focused = "cargo test --locked --offline --lib parser::accepts_header";
    let failure = "test parser::accepts_header ... FAILED";
    for sequence in [1, 2] {
        failure_tracker::record_failed_focused_test_with_source_for_session(
            &buffer,
            focused,
            failure,
            "",
            failure_tracker::FailureEvidence::validated(
                None,
                [sequence as u8; 32],
                sequence,
                "session-a",
            ),
        );
    }
    for sequence in [3, 4] {
        failure_tracker::record_failed_focused_test_with_source_for_session(
            &buffer,
            "cargo test --locked --offline --lib unrelated::still_failing",
            "test unrelated::still_failing ... FAILED",
            "",
            failure_tracker::FailureEvidence::validated(
                None,
                [sequence as u8; 32],
                sequence,
                "session-a",
            ),
        );
    }
    assert!(check_before_focused_test_for_session(&buffer, focused, None, "session-a").is_some());
    assert_eq!(
        buffer
            .lock()
            .unwrap()
            .focused_libtest_deferred_names
            .as_deref(),
        Some(["parser::accepts_header".to_owned()].as_slice())
    );

    reconcile_focused_test_passes_for_session(
        &buffer,
        "cargo test --locked --offline --lib",
        "test unrelated::still_failing ... FAILED\ntest parser::accepts_header ... ok\ntest result: FAILED. 1 passed; 1 failed",
        "",
        "session-a",
    );

    let state = buffer.lock().unwrap();
    assert_eq!(state.failures.len(), 1);
    assert!(state.focused_libtest_deferral.is_none());
    assert!(state.focused_libtest_deferred_names.is_none());
    drop(state);
    let failures = test_focused_failure_snapshot(&buffer);
    assert_eq!(failures[0].0, "unrelated::still_failing");
}

#[cfg(unix)]
#[test]
fn mixed_zero_row_and_unsupported_runs_do_not_reconcile_deferral() {
    for (command, output) in [
        (
            "cargo test --locked --offline --lib",
            "test other::unrelated ... ok\ntest result: ok. 1 passed; 0 failed",
        ),
        (
            "cargo test --locked --offline --lib",
            "test result: ok. 0 passed; 0 failed",
        ),
        (
            "cargo test --locked --lib",
            "test parser::accepts_header ... ok",
        ),
    ] {
        let buffer = Arc::new(Mutex::new(HandoffState::default()));
        activate_changed_source_retry_session(&buffer, "session-a");
        let focused = "cargo test --locked --offline --lib parser::accepts_header";
        let failure = "test parser::accepts_header ... FAILED";
        for sequence in [1, 2] {
            failure_tracker::record_failed_focused_test_with_source_for_session(
                &buffer,
                focused,
                failure,
                "",
                failure_tracker::FailureEvidence::validated(
                    None,
                    [sequence as u8; 32],
                    sequence,
                    "session-a",
                ),
            );
        }
        assert!(
            check_before_focused_test_for_session(&buffer, focused, None, "session-a").is_some()
        );

        reconcile_focused_test_passes_for_session(&buffer, command, output, "", "session-a");

        let state = buffer.lock().unwrap();
        assert_eq!(state.failures.len(), 1);
        assert!(state.focused_libtest_deferral.is_some());
        drop(state);
        let failures = test_focused_failure_snapshot(&buffer);
        assert_eq!(failures[0].1, 2);
    }
}

#[cfg(unix)]
#[test]
fn partial_unfiltered_pass_keeps_the_session_deferral_until_every_deferred_case_passes() {
    let buffer = Arc::new(Mutex::new(HandoffState::default()));
    activate_changed_source_retry_session(&buffer, "session-a");
    let focused = "cargo test --locked --offline --lib parser::accepts";
    let failures = "test parser::accepts_header ... FAILED\ntest parser::accepts_body ... FAILED";
    for sequence in [1, 2] {
        failure_tracker::record_failed_focused_test_with_source_for_session(
            &buffer,
            focused,
            failures,
            "",
            failure_tracker::FailureEvidence::validated(
                None,
                [sequence as u8; 32],
                sequence,
                "session-a",
            ),
        );
    }
    assert!(check_before_focused_test_for_session(&buffer, focused, None, "session-a").is_some());

    reconcile_focused_test_passes_for_session(
        &buffer,
        "cargo test --locked --offline --lib",
        "test parser::accepts_header ... ok\ntest unrelated::still_failing ... FAILED\ntest result: FAILED. 1 passed; 1 failed",
        "",
        "session-a",
    );

    let state = buffer.lock().unwrap();
    assert!(state.focused_libtest_deferral.is_some());
    assert_eq!(
        state.focused_libtest_deferred_names.as_deref(),
        Some(
            [
                "parser::accepts_body".to_owned(),
                "parser::accepts_header".to_owned()
            ]
            .as_slice()
        )
    );
    assert_eq!(state.failures.len(), 1);
    drop(state);
    let failures = test_focused_failure_snapshot(&buffer);
    assert_eq!(failures[0].0, "parser::accepts_body");
    assert_eq!(failures[0].1, 2);
}
