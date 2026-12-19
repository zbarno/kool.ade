use super::ExecutionMode;

mod application_boundary;
#[cfg(unix)]
mod computer_use_bridge;
#[cfg(windows)]
#[path = "execution_security/computer_use_bridge_windows.rs"]
mod computer_use_bridge;
mod mcp_server;
#[path = "execution_security/profiles.rs"]
mod profiles;
#[path = "execution_security/provider_contained_launch.rs"]
mod provider_contained_launch;
#[path = "execution_security/provider_eligibility.rs"]
mod provider_eligibility;
#[path = "execution_security/provider_evidence_feed.rs"]
mod provider_evidence_feed;
#[cfg(unix)]
mod session_bridge;
#[cfg(windows)]
#[path = "execution_security/session_bridge_windows.rs"]
mod session_bridge;

pub(crate) const MAX_COMMAND_TIMEOUT_SECONDS: u64 = 1200;
pub(crate) const BRIDGE_RESPONSE_GRACE_SECONDS: u64 = 10;
pub(crate) const MCP_TRANSPORT_MARGIN_SECONDS: u64 = 30;

#[derive(Debug)]
pub(super) struct SessionResponseReadTimeout(pub(super) std::io::Error);

impl std::fmt::Display for SessionResponseReadTimeout {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "session bridge response read timed out: {}",
            self.0
        )
    }
}

impl std::error::Error for SessionResponseReadTimeout {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.0)
    }
}

pub(crate) const fn codex_tool_timeout_seconds() -> u64 {
    MAX_COMMAND_TIMEOUT_SECONDS + BRIDGE_RESPONSE_GRACE_SECONDS + MCP_TRANSPORT_MARGIN_SECONDS
}
#[cfg(test)]
pub(crate) use application_boundary::auto_remote_session_for_retry_test;
#[cfg(test)]
pub(crate) fn request_remote_dependency_over_application_bridge(
    scratch: &std::path::Path,
    session: std::sync::Arc<crate::execution::session::ExecutionSession>,
    task_id: String,
    resource_bridge: Option<std::sync::Arc<crate::harness::resource_bridge::ResourceBridge>>,
    need: crate::harness::DependencyNeed,
) -> anyhow::Result<session_bridge::DependencyRelayStartResponse> {
    let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let bridge = session_bridge::SessionBridge::start(
        scratch,
        session,
        task_id,
        "implementation".into(),
        cancel,
        resource_bridge,
        None,
    )?;
    session_bridge::request_dependency(&scratch.join("mcp-config.json"), &bridge.binding, need)
}

#[cfg(all(test, unix))]
pub(crate) use session_bridge::stage_cache_through_application_bridge;

/// Inherited variables that can inject startup code, choose arbitrary Git
/// configuration, or redirect developer shells and IDE integrations into a CLI.
/// Provider authentication/model transport variables are intentionally retained.
pub(crate) const UNSAFE_PROVIDER_LAUNCH_ENV: &[&str] = &[
    "NODE_OPTIONS",
    "NODE_PATH",
    "BUN_OPTIONS",
    "BUN_CONFIG",
    "BASH_ENV",
    "ENV",
    "PYTHONPATH",
    "PYTHONHOME",
    "PYTHONSTARTUP",
    "RUBYOPT",
    "PERL5OPT",
    "LD_PRELOAD",
    "LD_LIBRARY_PATH",
    "DYLD_INSERT_LIBRARIES",
    "DYLD_LIBRARY_PATH",
    "GIT_CONFIG",
    "GIT_CONFIG_GLOBAL",
    "GIT_CONFIG_SYSTEM",
    "GIT_CONFIG_PARAMETERS",
    "GIT_CONFIG_COUNT",
    "GIT_ASKPASS",
    "SSH_ASKPASS",
    "RUSTC_WRAPPER",
    "RUSTC_WORKSPACE_WRAPPER",
    "VSCODE_IPC_HOOK",
    "VSCODE_IPC_HOOK_CLI",
    "VSCODE_GIT_ASKPASS_MAIN",
    "VSCODE_GIT_ASKPASS_NODE",
    "VSCODE_GIT_IPC_HANDLE",
    "ELECTRON_RUN_AS_NODE",
    "CLAUDE_CODE_SHELL_PREFIX",
];

pub(crate) use application_boundary::PrivateDirectory;
pub(crate) use application_boundary::{
    ApplicationBoundary, CliProvider, ProfileProbeEvidence, ValidatedProviderLaunch,
    ensure_claude_update_policy, opencode_has_custom_provider_settings,
};
#[cfg(test)]
pub(crate) use application_boundary::{override_test_app_binary, override_test_resource_budgets};

/// Confirm that the installed CLI exposes the invocation and isolation
/// controls required by its clean application launch profile.
pub(crate) fn verify_scriptable_invocation(
    provider_id: &str,
    executable: &std::path::Path,
    version: &str,
) -> anyhow::Result<()> {
    let provider = CliProvider::from_id(provider_id)
        .ok_or_else(|| anyhow::anyhow!("unknown CLI provider '{provider_id}'"))?;
    ProfileProbeEvidence::probe(provider, executable, version.to_owned()).map(|_| ())
}
pub(crate) use mcp_server::CheckHandoffGuard as ImplementationCheckHandoff;
#[cfg(unix)]
pub(crate) use mcp_server::FailureEvidence as ImplementationFailureEvidence;
pub(crate) use mcp_server::StageOutArchiveFailure as ImplementationStageOutArchiveFailure;
#[cfg(all(test, unix))]
pub(crate) use mcp_server::record_successful_source_inspection as record_implementation_source_inspection;
pub(crate) use mcp_server::serve as serve_mcp_server;
#[cfg(unix)]
pub(crate) use mcp_server::{
    Handoff as ImplementationCheckHandoffBuffer,
    activate_changed_source_retry_session as activate_implementation_retry_session,
    arm_changed_source_retry as arm_implementation_changed_source_retry,
    changed_source_retry_session_is_active as implementation_retry_session_is_active,
    check_before_focused_test_for_session as check_implementation_focused_test_for_session,
    clear_changed_source_retry_for_session as clear_implementation_changed_source_retry_for_session,
    deactivate_changed_source_retry_session as deactivate_implementation_retry_session,
    expire_changed_source_retry_for_session as expire_implementation_changed_source_retry_for_session,
    focused_diagnostic_strategy_digest as implementation_diagnostic_strategy_digest,
    reconcile_focused_test_passes_for_session as reconcile_implementation_focused_test_passes_for_session,
    record_failed_focused_test_with_source as record_implementation_failed_focused_test_with_source,
    record_failed_focused_test_with_strategy_digest_for_session as record_implementation_failed_focused_test_with_strategy_digest_for_session,
    record_stage_out_archive_outcome_for_session as record_implementation_stage_out_archive_outcome_for_session,
    record_successful_focused_check_for_session as record_implementation_focused_check_for_session,
    record_successful_source_inspection_for_session as record_implementation_source_inspection_for_session,
};
#[cfg(test)]
pub(crate) use mcp_server::{
    check_before_focused_test as check_implementation_focused_test,
    reconcile_focused_test_passes as reconcile_implementation_focused_test_passes,
    record_failed_focused_test_with_strategy_digest as record_implementation_failed_focused_test_with_strategy_digest,
    record_stage_out_archive_outcome as record_implementation_stage_out_archive_outcome,
    record_successful_focused_check as record_implementation_focused_check,
    test_focused_failure_snapshot as test_implementation_focused_failure_snapshot,
};
pub(crate) use profiles::{profile_block_reason, profile_evidence_id, task_execution_block_reason};
pub(crate) use provider_contained_launch::{
    ContainedLaunchError, ContainedLaunchPlan, plan_contained_launch, run_planned_contained,
};
#[cfg(test)]
pub(crate) use provider_eligibility::ContainedImagePin;
pub(crate) use provider_eligibility::ProviderContainmentEvidence;
#[cfg(test)]
pub(crate) use provider_evidence_feed::detect_platform_fact;
pub(crate) use provider_evidence_feed::snapshot as provider_evidence_snapshot;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FilesystemScope {
    PrivateCliDirectoryAndAssignedCloneAllowlist,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NetworkPolicy {
    NoAmbientNetwork,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ToolOperations {
    SandboxedShellAndBrokeredResources,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DependencyPolicy {
    ApplicationAuthorizationBroker,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CredentialPolicy {
    ProviderManagedButUnavailableToRepositoryCommands,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProcessIsolation {
    DockerExecutionSession,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ExecutionSecurityPolicy {
    pub filesystem: FilesystemScope,
    pub network: NetworkPolicy,
    pub tool_operations: ToolOperations,
    pub dependency_requests: DependencyPolicy,
    pub credentials: CredentialPolicy,
    pub process_isolation: ProcessIsolation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct HarnessCapabilities {
    pub policy: ExecutionSecurityPolicy,
    modes: &'static [ExecutionMode],
}

impl HarnessCapabilities {
    pub(crate) fn supports(self, mode: ExecutionMode) -> bool {
        self.modes.contains(&mode)
    }

    pub(crate) fn settings_summary(self) -> &'static str {
        match self.policy {
            ExecutionSecurityPolicy {
                filesystem: FilesystemScope::PrivateCliDirectoryAndAssignedCloneAllowlist,
                network: NetworkPolicy::NoAmbientNetwork,
                tool_operations: ToolOperations::SandboxedShellAndBrokeredResources,
                dependency_requests: DependencyPolicy::ApplicationAuthorizationBroker,
                credentials: CredentialPolicy::ProviderManagedButUnavailableToRepositoryCommands,
                process_isolation: ProcessIsolation::DockerExecutionSession,
            } => {
                "Supported provider CLIs stay on the host for authentication and model connection, start in a private working directory, and are configured with native repository tools disabled; account-managed settings may override provider flags. Application-provided repository tools run through Kool.ad/e's MCP session and Docker ExecutionSession, bound to the selected workspace and execution mode. Docker mounts only the app-assigned task clone writable for bounded planning or implementation; ordinary planning evidence is mounted read-only. Containers receive no provider credentials or ambient network. Dependency and public-resource access remains application-mediated. Provider launches and probes remove inherited startup-code, shell-init, loader, Git-config, and IDE-connection variables while retaining provider auth and model transport. Locally visible host hooks, commands, and extra MCP servers are rejected; any local Claude Code managed-settings file or drop-in is rejected, and its host-side MCP shell-prefix override is removed. Codex account-managed policy may still supply host-side hooks, helper commands, MCP servers, or feature settings that are not contained by the application; see issue #725. Claude Code task execution remains blocked when this policy cannot be contained. Claude Code is unavailable under WSL because it can inherit Windows-managed policy that Kool.ad/e cannot inspect."
            }
        }
    }
}

static SUPPORTED_MODES: [ExecutionMode; 9] = ExecutionMode::ALL;
const APPLICATION_CAPABILITIES: HarnessCapabilities = HarnessCapabilities {
    policy: ExecutionSecurityPolicy {
        filesystem: FilesystemScope::PrivateCliDirectoryAndAssignedCloneAllowlist,
        network: NetworkPolicy::NoAmbientNetwork,
        tool_operations: ToolOperations::SandboxedShellAndBrokeredResources,
        dependency_requests: DependencyPolicy::ApplicationAuthorizationBroker,
        credentials: CredentialPolicy::ProviderManagedButUnavailableToRepositoryCommands,
        process_isolation: ProcessIsolation::DockerExecutionSession,
    },
    modes: &SUPPORTED_MODES,
};

pub(crate) fn for_harness(id: &str) -> Option<HarnessCapabilities> {
    let supported = [
        "pi",
        "codex",
        "claude",
        "claude code",
        "antigravity",
        "opencode",
        "open code",
        "copilot",
        "copilot cli",
    ];
    supported
        .iter()
        .any(|name| id.trim().eq_ignore_ascii_case(name))
        .then_some(APPLICATION_CAPABILITIES)
}

pub(crate) fn implementation_route_available(id: &str) -> bool {
    supports_mode_contract(id, ExecutionMode::Implementation)
}

/// Whether a provider adapter in this build implements the selected mode.
/// Discovery combines this with the installed CLI's verified launch profile.
pub(crate) fn supports_mode_contract(id: &str, mode: ExecutionMode) -> bool {
    profile_block_reason(id, mode.profile()).is_none()
        && for_harness(id).is_some_and(|capabilities| capabilities.supports(mode))
}

/// Whether this build has a configured app-owned MCP adapter and execution
/// policy for every public mode and role of a supported CLI. This records the
/// application bridge contract; a live Docker target is probed separately.
pub(crate) fn supports_provider_adapter_contract(id: &str) -> bool {
    let Some(provider) = CliProvider::from_id(id) else {
        return false;
    };
    if for_harness(id).is_none() {
        return false;
    }
    let profile = provider.profile_requirements();
    !profile.capabilities.is_empty()
        && !profile.launch_tokens.is_empty()
        && !profile.environment_keys.is_empty()
}

pub(crate) fn summary_for_harness(id: &str) -> &'static str {
    if let Some(reason) = task_execution_block_reason(id) {
        return reason;
    }
    for_harness(id).map_or(
        "Repository execution is disabled because this CLI has no application-owned sandbox policy.",
        HarnessCapabilities::settings_summary,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_supported_cli_advertises_the_shared_application_owned_policy() {
        for id in ["pi", "opencode", "copilot", "antigravity"] {
            let capabilities = for_harness(id).unwrap();
            assert!(capabilities.supports(ExecutionMode::Implementation), "{id}");
            assert!(
                ExecutionMode::ALL
                    .into_iter()
                    .filter(|mode| mode.profile() == crate::harness::ExecutionProfile::Worker)
                    .all(|mode| supports_mode_contract(id, mode))
            );
            assert_eq!(
                capabilities.policy.process_isolation,
                ProcessIsolation::DockerExecutionSession
            );
            assert!(implementation_route_available(id), "{id}");
        }
        assert!(supports_mode_contract("pi", ExecutionMode::Manager));
        for id in ["opencode", "copilot"] {
            assert!(!supports_mode_contract(id, ExecutionMode::Manager), "{id}");
            assert!(
                supports_mode_contract(id, ExecutionMode::Implementation),
                "{id}"
            );
        }
        assert!(!supports_mode_contract(
            "antigravity",
            ExecutionMode::Manager
        ));
        assert!(supports_mode_contract(
            "antigravity",
            ExecutionMode::Implementation
        ));
        assert!(!supports_mode_contract("claude", ExecutionMode::Planning));
        assert!(!supports_mode_contract(
            "claude",
            ExecutionMode::Implementation
        ));
        assert!(!implementation_route_available("claude code"));
        assert!(task_execution_block_reason("claude").is_some());
        assert!(supports_mode_contract("codex", ExecutionMode::Planning));
        assert!(supports_mode_contract(
            "codex",
            ExecutionMode::Implementation
        ));
        assert!(supports_mode_contract("codex", ExecutionMode::Manager));
        assert!(implementation_route_available("codex"));
        assert!(task_execution_block_reason("codex").is_none());
        assert!(for_harness("unknown").is_none());
        assert!(!implementation_route_available("unknown"));
    }
}
