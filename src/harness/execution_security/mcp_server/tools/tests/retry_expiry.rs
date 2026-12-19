use super::*;

#[cfg(unix)]
const MCP_CHILD_CONFIG: &str = "KOOLADE_TEST_MCP_CONFIG";
#[cfg(unix)]
const MCP_CHILD_ARGUMENTS: &str = "KOOLADE_TEST_MCP_ARGUMENTS";
#[cfg(unix)]
const MCP_CHILD_KIND: &str = "KOOLADE_TEST_MCP_KIND";

#[cfg(unix)]
struct ArmedRetry {
    _guard: super::super::super::CheckHandoffGuard,
    _scratch: tempfile::TempDir,
    _bridge: crate::harness::execution_security::session_bridge::SessionBridge,
    config: ServerConfig,
    buffer: crate::harness::execution_security::ImplementationCheckHandoffBuffer,
    command: &'static str,
}

#[cfg(unix)]
fn run_mcp_child(armed: &ArmedRetry, kind: &str, arguments: Value) {
    use std::process::Command;

    let config_path = armed._scratch.path().join("server.json");
    std::fs::write(&config_path, serde_json::to_vec(&armed.config).unwrap()).unwrap();
    let output = Command::new(std::env::current_exe().unwrap())
        .arg("mcp_child_dispatches_bash_over_application_socket")
        .arg("--nocapture")
        .env(MCP_CHILD_CONFIG, config_path)
        .env(
            MCP_CHILD_ARGUMENTS,
            serde_json::to_string(&arguments).unwrap(),
        )
        .env(MCP_CHILD_KIND, kind)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "MCP child failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[cfg(unix)]
#[test]
fn mcp_child_dispatches_bash_over_application_socket() {
    let (Ok(config_path), Ok(arguments), Ok(kind)) = (
        std::env::var(MCP_CHILD_CONFIG),
        std::env::var(MCP_CHILD_ARGUMENTS),
        std::env::var(MCP_CHILD_KIND),
    ) else {
        return;
    };
    let config: ServerConfig =
        serde_json::from_slice(&std::fs::read(&config_path).unwrap()).unwrap();
    let arguments: Value = serde_json::from_str(&arguments).unwrap();
    let result = bash(Path::new(&config_path), &config, &arguments);
    match kind.as_str() {
        "oversized" => assert!(result.unwrap_err().contains("up to 64 KiB")),
        "deferred" => {
            let (message, is_error) = result.unwrap();
            assert!(is_error);
            assert!(message.contains("not executed"));
        }
        "request-too-large" => {
            let (message, is_error) = result.unwrap();
            assert!(is_error);
            assert!(message.contains("Execution tool request exceeds size limit"));
            assert!(message.contains("command was not executed"));
            assert!(!message.contains("Docker execution session is unavailable"));
        }
        _ => panic!("unknown MCP child test mode"),
    }
}

#[cfg(unix)]
fn armed_retry() -> ArmedRetry {
    use std::sync::{Arc, atomic::AtomicBool};

    let session = Arc::new(crate::execution::session::telemetry_test_session());
    let workspace = session.workspace();
    let workspace_id = format!(
        "{}:{}:{}",
        workspace.project_id, workspace.task_id, workspace.source_sha
    );
    let task_id = workspace.task_id.clone();
    let guard = super::super::super::CheckHandoffGuard::begin(&workspace_id);
    let scratch = tempfile::tempdir().unwrap();
    let bridge = crate::harness::execution_security::session_bridge::SessionBridge::start(
        scratch.path(),
        session,
        task_id,
        "implementation".into(),
        Arc::new(AtomicBool::new(false)),
        None,
        None,
    )
    .unwrap();
    let buffer = super::super::super::CheckHandoffGuard::bridge_buffer(&workspace_id).unwrap();
    let command = "cargo test --locked --offline --lib parser::accepts_header";
    for sequence in [1, 2] {
        crate::harness::execution_security::record_implementation_failed_focused_test_with_source(
            &buffer,
            command,
            "test parser::accepts_header ... FAILED",
            "",
            crate::harness::execution_security::ImplementationFailureEvidence::validated(
                None,
                [4; 32],
                sequence,
                &bridge.binding.session_id,
            ),
        );
    }
    crate::harness::execution_security::arm_implementation_changed_source_retry(
        &buffer,
        [5; 32],
        3,
        &bridge.binding.session_id,
    );
    let config = ServerConfig {
        protocol_version: 2,
        access: BoundaryAccess::Implementation,
        session_id: bridge.binding.session_id.clone(),
        task_id: bridge.binding.task_id.clone(),
        workspace_id: bridge.binding.workspace_id.clone(),
        capability_id: bridge.binding.capability_id.clone(),
        target_id: Some(bridge.binding.target_id.clone()),
        target_arch: bridge.binding.target_arch.clone(),
        resource_socket: None,
        resource_cache: None,
        screenshot_access: None,
        investigation_authorization: None,
        computer_use: None,
        planner_reference: None,
        confirmed_app_owned_gates: Vec::new(),
    };
    ArmedRetry {
        _guard: guard,
        _scratch: scratch,
        _bridge: bridge,
        config,
        buffer,
        command,
    }
}

#[cfg(unix)]
#[test]
fn oversized_mcp_process_command_expires_retry_through_authenticated_session_socket() {
    // Production boundary: MCP tool dispatch to the application-owned session
    // over its Unix socket. Synthetic failures arm a retry; no Docker or SSH
    // is needed. The isolated session and socket are low setup cost.
    let armed = armed_retry();
    run_mcp_child(&armed, "oversized", json!({"command": "x".repeat(65_537)}));
    assert!(
        crate::harness::execution_security::check_implementation_focused_test_for_session(
            &armed.buffer,
            armed.command,
            None,
            &armed.config.session_id,
        )
        .is_some()
    );
}

#[cfg(unix)]
#[test]
fn deferred_mcp_process_command_expires_retry_through_authenticated_session_socket() {
    // Production boundary: deferred MCP commands still invalidate the retry
    // held by the application session. The socket crossing cannot be proven
    // by a unit test of the thread-local handoff helper; no Docker or SSH is
    // needed and setup is a local synthetic session.
    let mut armed = armed_retry();
    armed.config.confirmed_app_owned_gates =
        vec![crate::harness::AppOwnedFullSuiteGate::NextestLockedAllTargets];
    run_mcp_child(
        &armed,
        "deferred",
        json!({"command": "cargo +1.98.1 nextest run --locked --all-targets --no-fail-fast"}),
    );
    assert!(
        crate::harness::execution_security::check_implementation_focused_test_for_session(
            &armed.buffer,
            armed.command,
            None,
            &armed.config.session_id,
        )
        .is_some()
    );
}

#[cfg(unix)]
#[test]
fn serialized_oversized_mcp_request_expires_retry_through_authenticated_session_socket() {
    // Production boundary: the MCP client preflights the complete authenticated
    // bridge frame, then uses a small authenticated expiry frame when command
    // and binding metadata together exceed the server limit. No Docker or SSH
    // is needed; this uses an isolated synthetic session.
    let armed = armed_retry();
    run_mcp_child(
        &armed,
        "request-too-large",
        json!({"command": "x".repeat(65_500)}),
    );
    assert!(
        crate::harness::execution_security::check_implementation_focused_test_for_session(
            &armed.buffer,
            armed.command,
            None,
            &armed.config.session_id,
        )
        .is_some()
    );
}
