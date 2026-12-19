use super::super::super::{SessionBinding, SessionBridge, ToolRequest, call, call_with_strategy};
use super::super::check_handoff::{preflight_tool_request, record_check_outcome};
use crate::execution::{
    contract::{ExecutionPhaseTimingsV1, ExecutionResultV1, ResourceMetricsV1},
    errors::{ExecutionError, ExecutionErrorKind},
};
use std::sync::{Arc, atomic::AtomicBool};

#[path = "stage_out.rs"]
mod stage_out;

fn synthetic_output(
    exit_code: Option<i32>,
    failure: Option<ExecutionError>,
    timed_out: bool,
    cancelled: bool,
    stdout: &str,
) -> crate::execution::session::ExecutionOutput {
    crate::execution::session::ExecutionOutput {
        stdout: stdout.into(),
        stderr: String::new(),
        result: ExecutionResultV1 {
            schema_version: 1,
            execution_id: uuid::Uuid::new_v4().hyphenated().to_string(),
            exit_code,
            signal: None,
            timed_out,
            cancelled,
            metrics: ResourceMetricsV1 {
                cpu_millis: 0,
                peak_memory_bytes: 0,
                process_count: 0,
                disk_bytes: 0,
            },
            phase_timings: ExecutionPhaseTimingsV1::default(),
            artifacts: Vec::new(),
            failure,
        },
    }
}

fn tool_request(binding: &SessionBinding, command: &str) -> ToolRequest {
    ToolRequest {
        session_id: binding.session_id.clone(),
        capability_id: binding.capability_id.clone(),
        task_id: binding.task_id.clone(),
        workspace_id: binding.workspace_id.clone(),
        access: binding.access.clone(),
        command: command.into(),
        timeout_seconds: 30,
        diagnostic_strategy: None,
    }
}

#[test]
fn bound_session_bridge_defers_repeated_libtest_failures_and_resets_on_strategy_and_success() {
    // Production boundary: a ToolRequest crosses the Unix session bridge to
    // the server thread holding the assignment handoff buffer. Synthetic
    // execution outcomes provide stable libtest records; no Docker, SSH, or
    // provider is needed. Low setup cost: local socket and fake backend.
    let session = Arc::new(crate::execution::session::telemetry_test_session());
    let workspace = session.workspace();
    let workspace_id = format!(
        "{}:{}:{}",
        workspace.project_id, workspace.task_id, workspace.source_sha
    );
    let task_id = workspace.task_id.clone();
    let handoff =
        crate::harness::execution_security::ImplementationCheckHandoff::begin(&workspace_id);
    let scratch = tempfile::tempdir().unwrap();
    let bridge = SessionBridge::start(
        scratch.path(),
        session,
        task_id,
        "implementation".into(),
        Arc::new(AtomicBool::new(false)),
        None,
        None,
    )
    .unwrap();
    let buffer = crate::harness::execution_security::ImplementationCheckHandoff::bridge_buffer(
        &bridge.binding.workspace_id,
    )
    .expect("the bridge must capture the current assignment handoff before spawning its worker");
    let first_command = "cargo test --locked --offline --lib parser::accepts_header";
    let overlapping_command =
        "cargo +1.98.1 test --locked --offline --lib parser::accepts_header_and_body";
    let failed = synthetic_output(
        Some(101),
        Some(ExecutionError::new(
            ExecutionErrorKind::ExecutionFailed,
            "Command exited unsuccessfully",
            false,
        )),
        false,
        false,
        "test parser::accepts_header_and_body ... FAILED\ntest result: FAILED. 0 passed; 1 failed",
    );
    assert!(record_check_outcome(&buffer, first_command, &failed, None, None).is_none());
    assert!(record_check_outcome(&buffer, overlapping_command, &failed, None, None).is_some());

    let config_path = scratch.path().join("mcp-config.json");
    for command in [first_command, overlapping_command] {
        let response = call(&config_path, &bridge.binding, command, 5).unwrap();
        assert!(response.is_error);
        assert!(
            response
                .stdout
                .contains("Inspect the relevant source boundary")
        );
        assert!(response.exit_code.is_none());
    }

    let strategy_call = call_with_strategy(
        &config_path,
        &bridge.binding,
        overlapping_command,
        5,
        Some("derive inputs from the parser contract"),
    )
    .unwrap();
    // This synthetic backend exit status exercises bridge completion only;
    // it has no libtest records and is not treated as a test pass.
    assert_eq!(strategy_call.exit_code, Some(0));
    assert!(
        preflight_tool_request(
            &tool_request(&bridge.binding, first_command),
            &bridge.binding,
            Some(&buffer),
        )
        .unwrap()
        .is_some()
    );

    let zero_tests = synthetic_output(
        Some(0),
        None,
        false,
        false,
        "test result: ok. 0 passed; 0 failed",
    );
    assert!(record_check_outcome(&buffer, overlapping_command, &zero_tests, None, None).is_none());
    let unchanged_retry = preflight_tool_request(
        &tool_request(&bridge.binding, first_command),
        &bridge.binding,
        Some(&buffer),
    )
    .unwrap()
    .expect("zero libtest cases cannot reset the repeated failure");
    assert!(unchanged_retry.is_error);
    assert!(unchanged_retry.exit_code.is_none());
    assert!(
        preflight_tool_request(
            &tool_request(&bridge.binding, first_command),
            &bridge.binding,
            Some(&buffer)
        )
        .unwrap()
        .is_some()
    );
    let passed_test = synthetic_output(
        Some(0),
        None,
        false,
        false,
        "test parser::accepts_header_and_body ... ok\ntest result: ok. 1 passed; 0 failed",
    );
    assert!(record_check_outcome(&buffer, overlapping_command, &passed_test, None, None).is_none());
    assert!(
        preflight_tool_request(
            &tool_request(&bridge.binding, first_command),
            &bridge.binding,
            Some(&buffer)
        )
        .unwrap()
        .is_none()
    );
    drop(bridge);
    drop(handoff);
}

#[test]
fn infrastructure_timeout_and_cancellation_results_never_enter_the_failure_tracker() {
    let workspace_id = "project:task:source";
    let _guard =
        crate::harness::execution_security::ImplementationCheckHandoff::begin(workspace_id);
    let buffer =
        crate::harness::execution_security::ImplementationCheckHandoff::bridge_buffer(workspace_id)
            .unwrap();
    let command = "cargo test --locked --offline --lib parser::accepts_header";
    let stdout = "test parser::accepts_header ... FAILED";
    for output in [
        synthetic_output(
            Some(101),
            Some(ExecutionError::new(
                ExecutionErrorKind::WorkerDisconnected,
                "worker disconnected",
                true,
            )),
            false,
            false,
            stdout,
        ),
        synthetic_output(
            Some(101),
            Some(ExecutionError::new(
                ExecutionErrorKind::ExecutionFailed,
                "command timed out",
                false,
            )),
            true,
            false,
            stdout,
        ),
        synthetic_output(
            Some(101),
            Some(ExecutionError::new(
                ExecutionErrorKind::Cancelled,
                "command cancelled",
                false,
            )),
            false,
            true,
            stdout,
        ),
    ] {
        assert!(record_check_outcome(&buffer, command, &output, None, None).is_none());
    }
    assert!(
        crate::harness::execution_security::check_implementation_focused_test(
            &buffer, command, None
        )
        .is_none()
    );
}

#[test]
fn mixed_libtest_exit_clears_exact_passes_then_tracks_failures_without_success_credit() {
    // Production boundary: bridge execution outcomes reconcile names against
    // the shared handoff state. This verifies the mixed-exit branch and gate
    // receipt behavior beyond the parser unit tests; no Docker or SSH, low setup.
    let workspace_id = "project:task:source";
    let _guard =
        crate::harness::execution_security::ImplementationCheckHandoff::begin(workspace_id);
    let buffer =
        crate::harness::execution_security::ImplementationCheckHandoff::bridge_buffer(workspace_id)
            .unwrap();
    let a = "cargo test --locked --offline --lib parser::accepts_a";
    let b = "cargo test --locked --offline --lib parser::accepts_b";
    let broad = "cargo test --locked --offline --lib parser::accepts";
    let fail_a = synthetic_output(
        Some(101),
        None,
        false,
        false,
        "test parser::accepts_a ... FAILED\ntest result: FAILED. 0 passed; 1 failed",
    );
    let fail_b = synthetic_output(
        Some(101),
        None,
        false,
        false,
        "test parser::accepts_b ... FAILED\ntest result: FAILED. 0 passed; 1 failed",
    );
    for _ in 0..2 {
        record_check_outcome(&buffer, a, &fail_a, None, None);
        record_check_outcome(&buffer, b, &fail_b, None, None);
    }

    let mixed = synthetic_output(
        Some(101),
        None,
        false,
        false,
        "test parser::accepts_a ... ok\ntest parser::accepts_b ... FAILED\ntest result: FAILED. 1 passed; 1 failed",
    );
    let strategy = [7; 32];
    assert!(record_check_outcome(&buffer, broad, &mixed, Some(strategy), None).is_none());

    assert_eq!(
        crate::harness::execution_security::test_implementation_focused_failure_snapshot(&buffer),
        vec![("parser::accepts_b".to_owned(), 1, Some(strategy))]
    );
    assert!(_guard.commands().is_empty());
    assert!(
        crate::harness::execution_security::check_implementation_focused_test(&buffer, a, None)
            .is_none()
    );
    assert!(
        crate::harness::execution_security::check_implementation_focused_test(
            &buffer,
            b,
            Some("inspect the second parser case")
        )
        .is_none()
    );
}
