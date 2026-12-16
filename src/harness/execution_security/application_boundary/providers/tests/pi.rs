use super::super::{CliProvider, ProfileProbeEvidence, ValidatedProviderLaunch, configure};
use super::{test_boundary, test_boundary_for_mode};
use crate::harness::{ExecutionMode, ExecutionProfile, ToolAccess};
use std::path::Path;

#[test]
fn pi_only_registers_read_only_application_mcp_for_planning() {
    let boundary = test_boundary(ToolAccess::ReadOnly);
    let mut argv = Vec::new();
    let mut env = Vec::new();
    configure(&boundary, CliProvider::Pi, &mut argv, &mut env).unwrap();
    assert!(
        argv.windows(2)
            .any(|args| args == ["--tools", "koolade_bash"])
    );
    assert!(!argv.iter().any(|arg| arg == "read,grep,find,ls"));
    assert!(
        !argv
            .iter()
            .any(|arg| arg == "koolade_resource,koolade_dependency")
    );
    assert!(!argv.iter().any(|arg| arg == "--skill"));
    assert!(argv.iter().any(|arg| arg == "--extension"));
    assert!(env.iter().any(|(key, _)| key == "KOOLADE_MCP_COMMAND"));
    let private_tmp = boundary.working_directory().to_string_lossy().into_owned();
    for key in ["TMPDIR", "TMP", "TEMP"] {
        assert_eq!(
            env.iter()
                .find(|(name, _)| name == key)
                .map(|(_, value)| value),
            Some(&private_tmp),
            "Pi temporary files must stay in this private execution directory"
        );
    }
    let extension =
        std::fs::read_to_string(boundary.working_directory().join("pi-koolade-mcp.ts")).unwrap();
    assert!(extension.contains("tools/call"));
    assert!(extension.contains("KOOLADE_MCP_TOOLS"));
    assert!(extension.contains("full_suite_diagnostic: Type.Optional(Type.Object"));
    assert!(extension.contains("enum: [\"failure_diagnosis\", \"task_requirement\"]"));
    assert!(extension.contains("reference: Type.String({ maxLength: 512 })"));
    assert!(extension.contains("question: Type.String({ maxLength: 512 })"));
    assert!(!extension.contains("node:fs"));
    assert!(!extension.contains("node:child_process.*exec"));
}

#[test]
fn pi_assigned_planning_accepts_only_the_curated_skill_with_bounded_tools() {
    let provider = CliProvider::Pi;
    let boundary = test_boundary(ToolAccess::BoundedImplementation);
    let mut argv = vec!["/bin/true".into()];
    let requirements = provider.profile_requirements();
    argv.extend(requirements.launch_tokens().iter().map(|token| {
        if token.ends_with('=') {
            format!("{token}read")
        } else {
            (*token).to_owned()
        }
    }));
    let mut env = requirements
        .environment_keys()
        .iter()
        .map(|key| ((*key).into(), "/tmp/profile".into()))
        .collect::<Vec<_>>();
    configure(&boundary, provider, &mut argv, &mut env).unwrap();
    let evidence = ProfileProbeEvidence::validated(
        provider,
        Path::new("/bin/true"),
        "0.30.1".into(),
        provider.profile_requirements().capabilities,
    )
    .unwrap();

    ValidatedProviderLaunch::bind_for_workspace_with_access(
        evidence,
        ExecutionMode::Planning,
        ToolAccess::BoundedImplementation,
        argv.clone(),
        boundary.working_directory(),
        env.clone(),
        boundary.working_directory(),
    )
    .expect("assigned planning may use the exact app-curated skill and bounded tool profile");

    let mut ordinary_checkout = argv;
    let tools = ordinary_checkout
        .iter_mut()
        .find(|argument| argument.starts_with("koolade_bash"))
        .unwrap();
    *tools = "koolade_bash".into();
    let env = env
        .into_iter()
        .map(|(name, value)| {
            if name == "KOOLADE_MCP_TOOLS" {
                (name, serde_json::json!(["koolade_bash"]).to_string())
            } else {
                (name, value)
            }
        })
        .collect();
    assert!(
        ValidatedProviderLaunch::bind_for_workspace(
            ProfileProbeEvidence::validated(
                provider,
                Path::new("/bin/true"),
                "0.30.1".into(),
                provider.profile_requirements().capabilities,
            )
            .unwrap(),
            ExecutionMode::Planning,
            ordinary_checkout,
            boundary.working_directory(),
            env,
            boundary.working_directory(),
        )
        .is_err()
    );
}

#[test]
fn pi_implementation_registers_only_application_owned_brokered_tools() {
    let boundary = test_boundary(ToolAccess::BoundedImplementation);
    let mut argv = Vec::new();
    let mut env = Vec::new();
    configure(&boundary, CliProvider::Pi, &mut argv, &mut env).unwrap();
    assert!(argv.windows(2).any(|args| {
        args == [
            "--tools",
            "koolade_bash,koolade_resource,koolade_dependency",
        ]
    }));
    for native_tool in ["read", "write", "edit", "bash", "grep", "find", "ls"] {
        assert!(!argv.iter().any(|arg| arg == native_tool));
    }
    let tools = env
        .iter()
        .find(|(key, _)| key == "KOOLADE_MCP_TOOLS")
        .map(|(_, value)| serde_json::from_str::<Vec<String>>(value).unwrap())
        .unwrap();
    assert_eq!(
        tools,
        ["koolade_bash", "koolade_resource", "koolade_dependency"]
    );
    let skill_args = argv
        .windows(2)
        .find(|pair| pair[0] == "--skill")
        .expect("worker receives one explicitly selected app-owned skill");
    let skill_path = std::path::Path::new(&skill_args[1]);
    assert!(skill_path.starts_with(boundary.working_directory()));
    let skill = std::fs::read_to_string(skill_path).unwrap();
    assert!(skill.contains("Use only the Kool.ad/e tools provided in this session"));
    assert!(!skill.contains("shell"));
    assert!(!env.iter().any(|(key, _)| {
        key.contains("API_KEY") || key.contains("TOKEN") || key.contains("SECRET")
    }));
}

#[test]
fn pi_assigned_planning_keeps_brokered_tools_without_implementation_skill() {
    let boundary = test_boundary_for_mode(
        ToolAccess::BoundedImplementation,
        ExecutionProfile::Worker,
        ExecutionMode::Planning,
    );
    let mut argv = Vec::new();
    let mut env = Vec::new();
    configure(&boundary, CliProvider::Pi, &mut argv, &mut env).unwrap();

    assert!(argv.windows(2).any(|args| {
        args == [
            "--tools",
            "koolade_bash,koolade_resource,koolade_dependency",
        ]
    }));
    assert!(argv.iter().any(|argument| argument == "--extension"));
    assert!(!argv.iter().any(|argument| argument == "--skill"));
}

#[test]
fn pi_manager_suppresses_skills_and_keeps_read_only_brokered_tools() {
    let mut boundary = test_boundary(ToolAccess::ReadOnly);
    boundary.profile = ExecutionProfile::Manager;
    let mut argv = Vec::new();
    let mut env = Vec::new();
    configure(&boundary, CliProvider::Pi, &mut argv, &mut env).unwrap();

    assert!(!argv.iter().any(|argument| argument == "--skill"));
    assert!(!argv.iter().any(|argument| argument == "read,grep,find,ls"));
    assert!(
        argv.windows(2)
            .any(|pair| pair == ["--tools", "koolade_bash"])
    );
}

#[test]
fn pi_runtime_qa_reviewer_registers_the_screenshot_inspection_tool() {
    let boundary = test_boundary(ToolAccess::RuntimeQaScreenshots);
    let mut argv = Vec::new();
    let mut env = Vec::new();
    configure(&boundary, CliProvider::Pi, &mut argv, &mut env).unwrap();

    assert!(
        argv.windows(2)
            .any(|args| { args == ["--tools", "koolade_runtime_qa_screenshot"] })
    );
    let tools = env
        .iter()
        .find(|(key, _)| key == "KOOLADE_MCP_TOOLS")
        .map(|(_, value)| serde_json::from_str::<Vec<String>>(value).unwrap())
        .unwrap();
    assert_eq!(tools, ["koolade_runtime_qa_screenshot"]);

    let extension =
        std::fs::read_to_string(boundary.working_directory().join("pi-koolade-mcp.ts")).unwrap();
    assert!(extension.contains("allowedTools.has(\"koolade_runtime_qa_screenshot\")"));
    assert!(extension.contains("screenshot_id: Type.String"));
    assert!(
        extension
            .lines()
            .all(|line| !line.trim_start().starts_with("register(\"koolade_bash\""))
    );
}

#[test]
fn pi_without_an_application_session_has_no_tools_or_extension() {
    let boundary = test_boundary(ToolAccess::None);
    let mut argv = Vec::new();
    let mut env = Vec::new();
    configure(&boundary, CliProvider::Pi, &mut argv, &mut env).unwrap();
    assert_eq!(argv, ["--no-tools"]);
    assert!(env.is_empty());
}
