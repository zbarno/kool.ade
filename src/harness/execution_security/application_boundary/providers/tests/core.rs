use super::super::{CliProvider, configure};
use super::{read_json, test_boundary};
use crate::harness::ToolAccess;
use serde_json::Value;

#[test]
fn bounded_implementation_policy_contains_scoped_handoff_guidance() {
    let boundary = test_boundary(ToolAccess::BoundedImplementation);
    let policy = boundary.system_policy();
    for guidance in [
        "application-origin `implementation-request` evidence item",
        "check the latest UUID in `decision_refs` against the application-validated decisions evidence",
        "retain all active constraints without expanding scope",
        "address outstanding in-scope verification and fixture repairs before handoff",
        "Cite external evidence as reported in acceptance criteria",
        "List only runnable commands in verification",
        "never claim checks that did not run",
        "pending app-owned checks alone are not `human_action`",
        "cargo fetch --locked --offline",
        "cargo check --locked --offline --tests",
        "cargo test --locked --offline --lib <filter>",
        "not test passes",
        "Before expensive verification, compare prior reports with the assignment and source",
        "implement outstanding feasible in-scope production paths first and batch related edits",
        "Finish related edits and format changed Rust sources within the permitted task scope before the first expensive compilation",
        "Select one inclusive focused test filter covering all related cases instead of running a narrow filter followed by a broader series",
        "Keep working in the same call until all feasible assigned criteria are implemented and verified or a concrete blocker applies",
        "incomplete work or one passing test is not a reason to stop or report machine_repair",
        "one inclusive `cargo test --locked --offline --lib <filter>` filter that covers all related cases",
        "Avoid a separate check when that test builds the affected targets",
        "When required by instructions or coverage, run scoped `cargo check --locked --offline --tests` as its own standalone command",
        "Batch related read-only inspections",
        "only command in its own koolade_bash call on every retry",
        "no edits, formatting, wrappers, or other commands",
        "Only standalone exact commands qualify for configured build resources",
        "On task start or resume, first read the current task instructions and inspect preserved workspace changes",
        "with `grep` as a fallback if `rg` is unavailable",
        "Resolve the specific reported failed check before running other checks",
        "For a formatting-only correction, apply the reported formatting, then run standalone `cargo +1.98.1 fmt --all --check` first",
        "Do not rerun successful checks with unchanged inputs",
        "before the first offline build or test in a fresh or resumed session, if prepared dependency evidence is absent",
        "cargo fetch --locked --offline",
        "using the current lock identity",
        "`test -w PATH` exit 0 means the shell reports PATH writable; nonzero means it does not",
        "not the outer host sandbox or Git metadata",
        "Assess source writability only for assigned source paths through koolade_bash",
        "Git metadata remains read-only",
        "After implementing changes, verify the changed work",
        "Before first compilation and again before final handoff, reconcile every current application-validated direction, including required fixture and test corrections",
        "These current directions take priority over historical stop narratives; preserve genuine hard stops and task scope",
    ] {
        assert!(
            policy.contains(guidance),
            "missing policy guidance: {guidance}"
        );
    }
}

#[test]
fn runtime_qa_visual_policy_supplies_exact_trusted_review_contract() {
    let boundary = test_boundary(ToolAccess::RuntimeQaScreenshots);
    let policy = boundary.system_policy();
    for contract in [
        "independent Runtime QA visual reviewer",
        "Before making any visual judgment, call it",
        "Return exactly one JSON object matching ReviewVerdictV1",
        "\"subject_hash\": string",
        "\"tested_evidence_ids\": string[]",
        "\"coverage\":",
        "\"findings\":",
        "mark the affected requirement untested",
        "never pass it",
        "no unmet or untested behavior",
        "cite both the exact inspected screenshot ID and its `source_action` zero-based index written as a decimal string for every visual scenario",
        "also cite the relevant functional test ID when used",
        "never use aggregate manifest IDs",
        "Include every supplied requirement exactly once in coverage",
        "Make no claims unsupported by supplied or inspected evidence",
    ] {
        assert!(
            policy.contains(contract),
            "missing trusted contract: {contract}"
        );
    }
    assert_eq!(boundary.mcp_tool_names(), ["koolade_runtime_qa_screenshot"]);
}

#[test]
fn launch_profiles_carry_the_discoverable_version_and_capability_gates() {
    let claude = CliProvider::Claude.profile_requirements();
    assert_eq!(claude.minimum_version, Some((2, 1, 268)));
    assert!(!claude.supports_version((2, 1, 267)));
    assert!(claude.supports_version((2, 1, 268)));
    assert!(claude.supports_version((2, 2, 0)));

    let codex = CliProvider::Codex.profile_requirements();
    assert_eq!(codex.minimum_version, None);
    assert!(codex.requires_environment_key("CODEX_HOME"));
    let missing = codex.missing_capabilities(&[
        "--json",
        "--cd",
        "--sandbox",
        "--ephemeral",
        "--model",
        "--config",
        "--disable",
        "--ignore-user-config",
    ]);
    assert_eq!(missing, ["--skip-git-repo-check"]);

    let pi = CliProvider::Pi.profile_requirements();
    assert!(pi.capabilities.contains(&"--no-builtin-tools"));
    assert!(pi.capabilities.contains(&"xhigh"));
    let antigravity = CliProvider::Antigravity.profile_requirements();
    assert!(antigravity.requires_launch_token("--input-format"));
    assert!(antigravity.requires_environment_key("HOME"));
    for provider in [
        CliProvider::Pi,
        CliProvider::Codex,
        CliProvider::Claude,
        CliProvider::OpenCode,
        CliProvider::Copilot,
        CliProvider::Antigravity,
    ] {
        let requirements = provider.profile_requirements();
        assert!(!requirements.help_commands.is_empty(), "{provider:?}");
        assert!(!requirements.capabilities.is_empty(), "{provider:?}");
        assert!(
            requirements
                .missing_capabilities(requirements.capabilities)
                .is_empty(),
            "{provider:?}"
        );
    }
}

#[test]
fn codex_receives_only_the_private_application_mcp_server() {
    let boundary = test_boundary(ToolAccess::BoundedImplementation);
    let mut args = Vec::new();
    let mut env = Vec::new();
    configure(&boundary, CliProvider::Codex, &mut args, &mut env).unwrap();
    assert!(
        args.windows(2)
            .any(|pair| pair == ["--sandbox", "read-only"])
    );
    assert!(
        args.windows(2)
            .any(|pair| { pair == ["--cd", boundary.working_directory().to_str().unwrap()] })
    );
    assert!(args.iter().any(|arg| arg == "--ignore-user-config"));
    assert!(!args.iter().any(|arg| arg == "--ignore-rules"));
    assert!(args.iter().any(|arg| arg == "--skip-git-repo-check"));
    for disabled in [
        "shell_tool",
        "unified_exec",
        "workspace_dependencies",
        "memories",
        "view_image",
        "plugins",
    ] {
        assert!(args.windows(2).any(|pair| pair == ["--disable", disabled]));
    }
    assert!(
        args.iter()
            .any(|arg| arg.contains(boundary.server_name.as_str()))
    );
    assert!(args.iter().any(|arg| arg.contains("--internal-mcp-server")));
    let codex_home = env
        .iter()
        .find_map(|(name, value)| (name == "CODEX_HOME").then_some(value))
        .expect("Codex home is scoped to the application scratch directory");
    assert!(codex_home.starts_with(boundary.scratch.path.to_str().unwrap()));
    assert!(!codex_home.contains("/.codex"));
}

#[test]
fn private_boundary_files_are_created_with_restricted_permissions() {
    use std::os::unix::fs::PermissionsExt;
    let boundary = test_boundary(ToolAccess::BoundedImplementation);
    let config = boundary
        .scratch
        .write_json("private.json", &serde_json::json!({}))
        .unwrap();
    assert_eq!(
        boundary
            .scratch
            .path
            .metadata()
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    assert_eq!(
        config.metadata().unwrap().permissions().mode() & 0o777,
        0o600
    );
}

#[test]
fn no_access_mode_disables_native_repository_tools_for_every_supported_provider() {
    let boundary = test_boundary(ToolAccess::None);
    for provider in [
        CliProvider::Codex,
        CliProvider::Claude,
        CliProvider::Antigravity,
        CliProvider::OpenCode,
        CliProvider::Copilot,
        CliProvider::Pi,
    ] {
        let mut args = Vec::new();
        let mut env = Vec::new();
        configure(&boundary, provider, &mut args, &mut env).unwrap();
        assert!(boundary.mcp_tool_names().is_empty());
        match provider {
            CliProvider::Codex => assert!(
                args.windows(2)
                    .any(|pair| pair == ["--disable", "shell_tool"])
            ),
            CliProvider::Claude => assert!(args.windows(2).any(|pair| pair == ["--tools", ""])),
            CliProvider::Antigravity => assert!(args.iter().any(|arg| arg == "--sandbox")),
            CliProvider::OpenCode => {
                assert!(env.iter().any(|(key, _)| key == "OPENCODE_CONFIG_CONTENT"))
            }
            CliProvider::Copilot => assert!(
                args.iter().any(|arg| arg == "--available-tools=")
                    || args
                        .windows(2)
                        .any(|pair| pair == ["--available-tools", ""])
            ),
            CliProvider::Pi => assert_eq!(args, ["--no-tools"]),
        }
    }
    let claude: Value = read_json(&boundary.scratch.path.join("claude-mcp.json"));
    assert!(claude["mcpServers"].as_object().unwrap().is_empty());
    let antigravity: Value = read_json(&boundary.scratch.path.join(".agents/mcp_config.json"));
    assert!(antigravity["mcpServers"].as_object().unwrap().is_empty());
    let opencode: Value = read_json(&boundary.scratch.path.join("opencode.json"));
    assert!(opencode["mcp"].as_object().unwrap().is_empty());
    assert_eq!(opencode["tools"]["*"], false);
    assert_eq!(
        opencode["agent"][boundary.server_name.as_str()]["tools"]["*"],
        false
    );
    let copilot: Value = read_json(&boundary.scratch.path.join("copilot-mcp.json"));
    assert!(copilot["mcpServers"].as_object().unwrap().is_empty());
}

#[test]
fn every_host_provider_drops_node_startup_options() {
    for provider in [
        CliProvider::Codex,
        CliProvider::Claude,
        CliProvider::Antigravity,
        CliProvider::OpenCode,
        CliProvider::Copilot,
        CliProvider::Pi,
    ] {
        assert!(
            provider
                .excluded_child_environment()
                .contains(&"NODE_OPTIONS"),
            "{provider:?}"
        );
        assert_eq!(
            provider.excluded_child_environment(),
            crate::harness::execution_security::UNSAFE_PROVIDER_LAUNCH_ENV,
            "all provider launchers must use the same inherited-environment policy"
        );
    }
    for name in [
        "BUN_OPTIONS",
        "BASH_ENV",
        "PYTHONPATH",
        "LD_PRELOAD",
        "GIT_CONFIG_GLOBAL",
        "GIT_ASKPASS",
        "VSCODE_GIT_ASKPASS_MAIN",
        "VSCODE_IPC_HOOK_CLI",
        "CLAUDE_CODE_SHELL_PREFIX",
    ] {
        assert!(
            CliProvider::Claude
                .excluded_child_environment()
                .contains(&name),
            "{name}"
        );
    }
    for credential in ["OPENAI_API_KEY", "ANTHROPIC_API_KEY", "GEMINI_API_KEY"] {
        assert!(
            !CliProvider::Claude
                .excluded_child_environment()
                .contains(&credential),
            "authentication transport {credential} must remain available"
        );
    }
}
