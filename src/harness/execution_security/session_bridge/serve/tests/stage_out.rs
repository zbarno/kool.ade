use super::*;

#[test]
fn typed_stage_out_archive_failure_is_handed_off_once_and_cleared_by_next_outcome() {
    let workspace_id = "project:task:source";
    let _guard =
        crate::harness::execution_security::ImplementationCheckHandoff::begin(workspace_id);
    let buffer =
        crate::harness::execution_security::ImplementationCheckHandoff::bridge_buffer(workspace_id)
            .unwrap();
    let command = "cargo test --locked --offline --lib parser::accepts";
    let failure = synthetic_output(
        Some(1),
        Some(ExecutionError::new(
            ExecutionErrorKind::ExecutionFailed,
            "Container workspace archive exceeded its synchronization limit",
            false,
        )),
        false,
        false,
        "untrusted output is irrelevant",
    );
    record_check_outcome(&buffer, command, &failure, None, None);
    let captured = crate::harness::execution_security::ImplementationCheckHandoff::take_stage_out_archive_failure(&_guard).unwrap();
    use sha2::Digest as _;
    let expected: [u8; 32] = sha2::Sha256::digest(command.as_bytes()).into();
    assert_eq!(captured.command_sha256, expected);
    assert!(crate::harness::execution_security::ImplementationCheckHandoff::take_stage_out_archive_failure(&_guard).is_none());

    record_check_outcome(&buffer, command, &failure, None, None);
    let resolved = synthetic_output(Some(0), None, false, false, "success");
    record_check_outcome(&buffer, "cargo test other", &resolved, None, None);
    assert!(crate::harness::execution_security::ImplementationCheckHandoff::take_stage_out_archive_failure(&_guard).is_none());
}

#[test]
fn stage_out_archive_execution_error_branch_is_diagnosed_and_handed_off() {
    let workspace_id = "project:task:source";
    let _guard =
        crate::harness::execution_security::ImplementationCheckHandoff::begin(workspace_id);
    let buffer =
        crate::harness::execution_security::ImplementationCheckHandoff::bridge_buffer(workspace_id)
            .unwrap();
    let command = "cargo test --locked --offline --lib parser::accepts";
    let original_error = "Container workspace archive exceeded its synchronization limit";
    let error = ExecutionError::new(ExecutionErrorKind::ExecutionFailed, original_error, false);
    let session = crate::execution::session::telemetry_test_session();
    let binding = super::super::super::SessionBinding {
        session_id: "synthetic-session".into(),
        capability_id: "synthetic-capability".into(),
        task_id: "synthetic-task".into(),
        workspace_id: workspace_id.into(),
        access: "implementation".into(),
        target_id: "local".into(),
        target_arch: None,
    };
    crate::harness::execution_security::activate_implementation_retry_session(
        &buffer,
        &binding.session_id,
    );

    let response = super::super::super::response::tool_response_for_session(
        command,
        None,
        Err(error),
        &session,
        &binding,
        Some(&buffer),
    );

    assert!(response.is_error);
    assert_eq!(response.exit_code, None);
    assert_eq!(response.stderr, original_error);
    assert!(
        response
            .stdout
            .starts_with("The workspace archive exceeded its synchronization size limit")
    );
    use sha2::Digest as _;
    let expected: [u8; 32] = sha2::Sha256::digest(command.as_bytes()).into();
    assert_eq!(
        crate::harness::execution_security::ImplementationCheckHandoff::take_stage_out_archive_failure(&_guard)
            .unwrap()
            .command_sha256,
        expected
    );
}

#[test]
fn stage_out_archive_result_failure_uses_typed_classifier_in_response_helper() {
    let workspace_id = "project:task:source";
    let _guard =
        crate::harness::execution_security::ImplementationCheckHandoff::begin(workspace_id);
    let buffer =
        crate::harness::execution_security::ImplementationCheckHandoff::bridge_buffer(workspace_id)
            .unwrap();
    let command = "cargo test --locked --offline --lib parser::accepts";
    let output = synthetic_output(
        Some(1),
        Some(ExecutionError::new(
            ExecutionErrorKind::ExecutionFailed,
            "Container workspace archive exceeded its synchronization limit",
            false,
        )),
        false,
        false,
        "child output",
    );

    let response =
        super::super::super::response::tool_response(command, None, Ok(output), Some(&buffer));

    assert!(response.is_error);
    assert!(
        response
            .stdout
            .starts_with("The workspace archive exceeded its synchronization size limit")
    );
    assert!(response.stdout.ends_with("child output"));
    assert_eq!(response.stderr, "");
}

#[test]
fn archive_failure_text_in_stdout_does_not_trigger_diagnostic_or_replace_typed_marker() {
    let workspace_id = "project:task:source";
    let _guard =
        crate::harness::execution_security::ImplementationCheckHandoff::begin(workspace_id);
    let buffer =
        crate::harness::execution_security::ImplementationCheckHandoff::bridge_buffer(workspace_id)
            .unwrap();
    let failed_command = "cargo test --locked --offline --lib parser::accepts";
    let error = ExecutionError::new(
        ExecutionErrorKind::ExecutionFailed,
        "Container workspace archive exceeded its synchronization limit",
        false,
    );
    let session = crate::execution::session::telemetry_test_session();
    let binding = super::super::super::SessionBinding {
        session_id: "synthetic-session".into(),
        capability_id: "synthetic-capability".into(),
        task_id: "synthetic-task".into(),
        workspace_id: workspace_id.into(),
        access: "implementation".into(),
        target_id: "local".into(),
        target_arch: None,
    };
    crate::harness::execution_security::activate_implementation_retry_session(
        &buffer,
        &binding.session_id,
    );
    let _ = super::super::super::response::tool_response_for_session(
        failed_command,
        None,
        Err(error),
        &session,
        &binding,
        Some(&buffer),
    );

    let fake_stdout = "Container workspace archive exceeded its synchronization limit";
    let output = synthetic_output(Some(1), None, false, false, fake_stdout);
    let response = super::super::super::response::tool_response_for_session(
        "git diff --stat",
        None,
        Ok(output),
        &session,
        &binding,
        Some(&buffer),
    );

    assert_eq!(response.stdout, fake_stdout);
    use sha2::Digest as _;
    let expected: [u8; 32] = sha2::Sha256::digest(failed_command.as_bytes()).into();
    assert_eq!(
        crate::harness::execution_security::ImplementationCheckHandoff::take_stage_out_archive_failure(&_guard)
            .unwrap()
            .command_sha256,
        expected
    );
}
