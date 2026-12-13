#[cfg(unix)]
mod cancellation;
mod core;
mod invocation_matrix;
mod launch_profile;
mod pi;
mod provider_configs;
#[cfg(unix)]
mod provider_mcp_e2e;
mod role_authority;

use super::super::{ApplicationBoundary, PrivateDirectory};
use crate::harness::{ExecutionMode, ExecutionProfile, ToolAccess};
use serde_json::Value;
use std::{fs, path::PathBuf};

fn test_boundary(access: ToolAccess) -> ApplicationBoundary {
    test_boundary_for_profile(access, ExecutionProfile::Worker)
}

fn test_boundary_for_profile(access: ToolAccess, profile: ExecutionProfile) -> ApplicationBoundary {
    test_boundary_for_mode(access, profile, ExecutionMode::Implementation)
}

fn test_boundary_for_mode(
    access: ToolAccess,
    profile: ExecutionProfile,
    mode: ExecutionMode,
) -> ApplicationBoundary {
    let scratch = PrivateDirectory::create("koolade-provider-test").unwrap();
    ApplicationBoundary {
        scratch,
        server_name: "koolade_test_0123456789abcdef".into(),
        app_binary: Some(std::env::current_exe().unwrap()),
        server_config: (access != ToolAccess::None && access != ToolAccess::InvestigationBroker)
            .then(|| PathBuf::from("/tmp/server.json")),
        access,
        mode,
        profile,
        _session_bridge: None,
        _computer_use_bridge: None,
        _resource_bridge: None,
        execution_session: None,
        screenshot_review_audit: None,
        approved_project_guidance: None,
        codex_auth_strategy: std::sync::Mutex::new(None),
    }
}

#[test]
fn successful_provider_configuration_records_local_telemetry_attribution() {
    let session = std::sync::Arc::new(crate::execution::session::telemetry_test_session());
    let mut boundary = test_boundary(ToolAccess::None);
    boundary.execution_session = Some(session.clone());
    let mut argv = Vec::new();
    let mut env = Vec::new();

    boundary
        .configure(super::CliProvider::Codex, &mut argv, &mut env)
        .unwrap();
    boundary.set_telemetry_model(Some("gpt-5-codex"));

    assert_eq!(
        session.telemetry_attribution_for_test(),
        Some(("codex".into(), Some("gpt-5-codex".into())))
    );
}

#[test]
fn codex_mcp_tool_timeout_covers_command_bridge_and_transport_budgets() {
    let boundary = test_boundary(ToolAccess::BoundedImplementation);
    let mut argv = Vec::new();
    let mut env = Vec::new();

    boundary
        .configure(super::CliProvider::Codex, &mut argv, &mut env)
        .unwrap();

    assert!(argv.iter().any(|argument| {
        argument == "mcp_servers.koolade_test_0123456789abcdef.tool_timeout_sec=1240"
    }));
    assert_eq!(
        crate::harness::execution_security::codex_tool_timeout_seconds(),
        1240
    );
}

#[test]
fn every_supported_provider_has_a_stable_telemetry_id() {
    for (provider, expected) in [
        (super::CliProvider::Codex, "codex"),
        (super::CliProvider::Claude, "claude"),
        (super::CliProvider::Antigravity, "antigravity"),
        (super::CliProvider::OpenCode, "opencode"),
        (super::CliProvider::Copilot, "copilot"),
        (super::CliProvider::Pi, "pi"),
    ] {
        assert_eq!(provider.telemetry_id(), expected);
    }
}

fn read_json(path: &std::path::Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}
