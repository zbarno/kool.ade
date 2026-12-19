use super::*;

#[test]
fn implementation_bash_defers_canonical_full_suite_without_claiming_a_result() {
    let mut config = config(BoundaryAccess::Implementation);
    config.confirmed_app_owned_gates =
        vec![crate::harness::AppOwnedFullSuiteGate::NextestLockedAllTargets];
    let response = call(
        Path::new("/tmp/mcp/absent-server.json"),
        &config,
        "koolade_bash",
        &json!({
            "command": "cargo +1.98.1 nextest run --locked --all-targets --no-fail-fast"
        }),
    );
    assert_eq!(response["isError"], true);
    let text = response["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("was not executed"));
    assert!(text.contains("not a test result"));
    assert!(text.contains("Run a focused test"));
}

#[test]
fn unsupported_exact_library_command_is_preflighted_before_session_socket_lookup() {
    // Production boundary: the MCP tool router must reject unsupported exact
    // library filters before opening its application session. The absent socket
    // proves routing order; the bounded command proves ordinary dispatch still
    // attempts the session. No Docker or SSH is needed; setup is a missing path.
    let config_path = Path::new("/tmp/mcp/absent-session.json");
    let config = config(BoundaryAccess::Implementation);
    let exact = call(
        config_path,
        &config,
        "koolade_bash",
        &json!({
            "command": "cargo +1.98.1 test --locked --offline --lib parser::accepts_token -- --exact"
        }),
    );
    assert_eq!(exact["isError"], true);
    let exact_text = exact["content"][0]["text"].as_str().unwrap();
    assert!(exact_text.contains("Not executed by Kool.ad/e"));
    assert!(exact_text.contains("Could not expire the application-owned focused retry"));
    assert!(exact_text.contains("Run this canonical focused test as a standalone command"));
    assert!(!exact_text.contains("not a test result"));
    assert!(!exact_text.contains("Docker execution session is unavailable"));
    assert!(!exact_text.contains("Exit code:"));

    let bounded = call(
        config_path,
        &config,
        "koolade_bash",
        &json!({
            "command": "cargo +1.98.1 test --locked --offline --lib parser::accepts_token"
        }),
    );
    assert_eq!(bounded["isError"], true);
    let bounded_text = bounded["content"][0]["text"].as_str().unwrap();
    assert!(bounded_text.contains("Docker execution session is unavailable"));
    assert!(!bounded_text.contains("test result: ok"));
    assert!(!bounded_text.contains("Exit code:"));
}

#[test]
fn invalid_shell_input_keeps_no_execution_guidance_when_retry_expiry_fails() {
    let response = call(
        Path::new("/tmp/mcp/absent-session.json"),
        &config(BoundaryAccess::Implementation),
        "koolade_bash",
        &json!({}),
    );
    assert_eq!(response["isError"], true);
    let text = response["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("A non-empty shell command up to 64 KiB is required"));
    assert!(text.contains("no command was executed"));
    assert!(text.contains("Could not expire the application-owned focused retry"));
    assert!(!text.contains("Docker execution session is unavailable"));
}

#[test]
fn response_timeout_is_reported_as_unknown_outcome_not_docker_unavailability() {
    let diagnostic = diagnose_session_error(
        anyhow::Error::new(
            crate::harness::execution_security::SessionResponseReadTimeout(std::io::Error::from(
                std::io::ErrorKind::TimedOut,
            )),
        ),
        300,
    );
    assert!(diagnostic.contains("outcome is unknown"));
    assert!(diagnostic.contains("Never blindly replay a write"));
    assert!(!diagnostic.contains("Docker execution session is unavailable"));
}

#[test]
fn connect_or_write_timeout_is_not_reported_as_a_response_timeout() {
    let diagnostic = diagnose_session_error(
        anyhow::Error::from(std::io::Error::from(std::io::ErrorKind::TimedOut)),
        300,
    );
    assert!(diagnostic.contains("Docker execution session is unavailable"));
    assert!(!diagnostic.contains("outcome is unknown"));
}
