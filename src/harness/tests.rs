use super::*;
use crate::persistence::harness_settings::HarnessSettings;

fn temp_dir() -> std::path::PathBuf {
    std::env::temp_dir().join(format!("koolade-manual-cli-{}", uuid::Uuid::new_v4()))
}

fn planning_request(mode: ExecutionMode) -> PlanningRequest {
    let (progress_tx, _progress_rx) = std::sync::mpsc::channel();
    PlanningRequest {
        investigation_authorization: None,
        prompt_manifest: None,
        mode,
        task_id: Some("synthetic-task".into()),
        reasoning_level: "medium".into(),
        telemetry_phase: None,
        repo_root: std::path::PathBuf::from("/synthetic/project"),
        runtime_config_source: None,
        prompt_body: String::new(),
        system_instructions: String::new(),
        timeout: std::time::Duration::from_secs(1),
        progress_tx,
        cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        execution_workspace: None,
        destination_sha: None,

        authorization_verifier: None,
        review_identity: None,
        selected_reference: None,
        planner_reference_context: None,
        computer_use: None,
    }
}

fn runtime_qa_review_request() -> PlanningRequest {
    let mut request = planning_request(ExecutionMode::ReadOnlyAnalysis);
    request.telemetry_phase = Some("runtime_qa_review".into());
    request.prompt_manifest = Some(crate::harness::prompt_catalog::PromptManifest {
        role_version: "runtime_qa/v3".into(),
        system_template_sha256: "0".repeat(64),
        policy_template_sha256: "0".repeat(64),
        user_template_sha256: "0".repeat(64),
        output_schema_version: "ReviewVerdictV1".into(),
        privilege_profile: "read_only; isolated_fresh_review_context".into(),
        confirmed_full_suite_gates: Vec::new(),
    });
    request.review_identity = Some(crate::harness::ReviewExecutionIdentity {
        execution_id: "00000000-0000-4000-8000-000000000001".into(),
        session_id: "00000000-0000-4000-8000-000000000002".into(),
        runtime_qa_screenshot_review: None,
    });
    request.prompt_body = "reviewer execution 00000000-0000-4000-8000-000000000001 session 00000000-0000-4000-8000-000000000002".into();
    request
}

#[test]
fn reviewer_dispatch_requires_distinct_controller_identity_and_read_only_prompt() {
    let mut request = planning_request(ExecutionMode::ReadOnlyAnalysis);
    request.telemetry_phase = Some("independent_code_review".into());
    request.prompt_manifest = Some(crate::harness::prompt_catalog::PromptManifest {
        role_version: "code_review/v2".into(),
        system_template_sha256: "0".repeat(64),
        policy_template_sha256: "0".repeat(64),
        user_template_sha256: "0".repeat(64),
        output_schema_version: "1".into(),
        privilege_profile: "read_only; isolated_fresh_review_context".into(),
        confirmed_full_suite_gates: Vec::new(),
    });
    request.review_identity = Some(crate::harness::ReviewExecutionIdentity {
        execution_id: "00000000-0000-4000-8000-000000000001".into(),
        session_id: "00000000-0000-4000-8000-000000000002".into(),
        runtime_qa_screenshot_review: None,
    });
    request.prompt_body = "reviewer execution 00000000-0000-4000-8000-000000000001 session 00000000-0000-4000-8000-000000000002".into();
    assert!(super::validate_review_invocation(&request).is_ok());

    let execution_id = request
        .review_identity
        .as_ref()
        .unwrap()
        .execution_id
        .clone();
    request.review_identity.as_mut().unwrap().session_id = execution_id;
    assert!(super::validate_review_invocation(&request).is_err());
}

#[test]
fn plan_reviewer_dispatch_accepts_the_catalogued_role_in_its_own_phase() {
    let mut request = runtime_qa_review_request();
    let role = super::prompt_catalog::PromptRole::PlanReviewer;
    request.prompt_manifest.as_mut().unwrap().role_version = role.id().into();
    request.telemetry_phase = Some("independent_plan_review".into());
    assert!(super::validate_review_invocation(&request).is_ok());

    request.telemetry_phase = Some("independent_code_review".into());
    assert!(super::validate_review_invocation(&request).is_err());
    request.prompt_manifest.as_mut().unwrap().role_version = "unrecognized/v1".into();
    request.telemetry_phase = None;
    assert!(super::validate_review_invocation(&request).is_err());
}

#[test]
fn plan_reviewer_dispatch_accepts_only_a_fresh_review_bound_to_the_assigned_workspace() {
    use crate::harness::prompt_catalog::{
        EvidenceConfidentiality, EvidenceItem, EvidenceOrigin, PromptRole, RoleInputV1,
        RolePayloadV1, render_assigned_plan_review,
    };
    let mut request = runtime_qa_review_request();
    let workspace = crate::execution::contract::WorkspaceRef {
        project_id: "00000000-0000-4000-8000-000000000003".into(),
        task_id: "00000000-0000-4000-8000-000000000004".into(),
        source_sha: "a".repeat(40),
    };
    let role = PromptRole::PlanReviewer;
    let identity = request.review_identity.as_ref().unwrap();
    let rendered = render_assigned_plan_review(&RoleInputV1 {
        role,
        workspace_uid: workspace.project_id.clone(),
        feature_uid: "fixture-feature".into(),
        task_uid: Some(workspace.task_id.clone()),
        original_goal: "Review the assigned plan.".into(),
        approved_spec_ref: Some("plan-1".into()),
        approved_spec_hash: Some("b".repeat(64)),
        decision_refs: Vec::new(),
        evidence_manifest: vec![EvidenceItem {
            id: "assigned-repository:fixture-feature".into(),
            workspace_uid: workspace.project_id.clone(),
            origin: EvidenceOrigin::Application,
            confidentiality: EvidenceConfidentiality::WorkspacePrivate,
            source: "approved source revision".into(),
            content: workspace.source_sha.clone(),
        }],
        execution_policy_ref: "plan-review/read-only/v1".into(),
        output_schema_version: role.output_schema_version().into(),
        payload: RolePayloadV1::Review {
            subject_revision: "plan-1".into(),
            subject_hash: "b".repeat(64),
            author_run_id: "fixture-author".into(),
            reviewer_run_id: identity.execution_id.clone(),
            author_session_id: Some("00000000-0000-4000-8000-000000000005".into()),
            reviewer_session_id: Some(identity.session_id.clone()),
            requirements_matrix: vec!["REQ-1: pinned checkout".into()],
            explicit_exclusions: Vec::new(),
        },
    })
    .unwrap();
    request.prompt_manifest = Some(rendered.manifest);
    request.prompt_body = rendered.user;
    request.telemetry_phase = Some("independent_plan_review".into());
    request.mode = ExecutionMode::Investigation;
    request.task_id = Some(workspace.task_id.clone());
    request.execution_workspace = Some(workspace);
    assert!(validate_review_invocation(&request).is_ok());

    let mut wrong_task = request.clone();
    wrong_task.task_id = Some("00000000-0000-4000-8000-000000000006".into());
    assert!(validate_review_invocation(&wrong_task).is_err());

    let mut wrong_source = request.clone();
    wrong_source
        .execution_workspace
        .as_mut()
        .unwrap()
        .source_sha = "c".repeat(40);
    assert!(validate_review_invocation(&wrong_source).is_err());

    let mut wrong_role = request.clone();
    wrong_role.prompt_manifest.as_mut().unwrap().role_version = "code_review/v3".into();
    wrong_role.telemetry_phase = Some("independent_code_review".into());
    assert!(validate_review_invocation(&wrong_role).is_err());

    let mut writable = request;
    writable.mode = ExecutionMode::Implementation;
    assert!(validate_review_invocation(&writable).is_err());
}

#[test]
fn runtime_qa_reviewer_dispatch_uses_a_fresh_toolless_context() {
    let repository = tempfile::tempdir().unwrap();
    let mut request = runtime_qa_review_request();
    request.repo_root = repository.path().to_path_buf();
    assert!(super::validate_review_invocation(&request).is_ok());
    let boundary = crate::harness::execution_security::ApplicationBoundary::new(&request).unwrap();
    assert_eq!(boundary.access(), ToolAccess::None);

    let mut wrong_phase = request.clone();
    wrong_phase.telemetry_phase = Some("independent_code_review".into());
    assert!(super::validate_review_invocation(&wrong_phase).is_err());

    let mut writable_mode = request.clone();
    writable_mode.mode = ExecutionMode::Implementation;
    assert!(super::validate_review_invocation(&writable_mode).is_err());

    let mut attached_workspace = request;
    attached_workspace.execution_workspace = Some(crate::execution::contract::WorkspaceRef {
        project_id: "00000000-0000-4000-8000-000000000003".into(),
        task_id: "00000000-0000-4000-8000-000000000004".into(),
        source_sha: "a".repeat(40),
    });
    assert!(super::validate_review_invocation(&attached_workspace).is_err());
}

#[test]
fn application_boundary_applies_provider_profiles_across_every_mode() {
    for mode in ExecutionMode::ALL {
        let request = planning_request(mode);
        for provider in ["pi", "codex", "opencode", "copilot", "antigravity"] {
            let result = require_application_implementation_boundary(provider, &request);
            if mode.profile() == crate::harness::ExecutionProfile::Manager
                && !matches!(provider, "pi" | "codex")
            {
                let error = result.unwrap_err().detail();
                assert!(
                    error.contains("not for Man.ager") || error.contains("not verified"),
                    "{provider}: {error}"
                );
                assert!(error.contains("No CLI was started"), "{provider}: {error}");
            } else {
                result.unwrap();
            }
        }
        for provider in ["claude", "Claude Code"] {
            let error = require_application_implementation_boundary(provider, &request)
                .unwrap_err()
                .detail();
            assert!(error.contains("execution is unavailable"), "{error}");
            assert!(error.contains("No CLI was started"), "{error}");
        }
        let error = require_application_implementation_boundary("unsupported", &request)
            .unwrap_err()
            .detail();
        assert!(
            error.contains("no verified application-owned execution profile"),
            "{error}"
        );
        assert!(error.contains("No CLI was started"), "{error}");
    }
}

#[test]
fn providers_fail_closed_when_the_application_cannot_prepare_a_workspace() {
    let request = planning_request(ExecutionMode::Implementation);
    let providers: [(&str, &dyn AiHarness); 5] = [
        ("Codex", &CodexHarness),
        ("Claude Code", &ClaudeHarness),
        ("OpenCode", &OpenCodeHarness),
        ("Copilot CLI", &CopilotHarness),
        ("Antigravity", &AntigravityHarness),
    ];
    for (name, provider) in providers {
        let error = provider.execute(&request).unwrap_err().detail();
        if name == "Claude Code" {
            assert!(error.contains("managed hooks"), "{name}: {error}");
            assert!(error.contains("No CLI was started"), "{name}: {error}");
        } else {
            assert!(
                error.contains("sandbox") || error.contains("resource broker"),
                "{name}: {error}"
            );
        }
    }
}

#[test]
#[cfg(unix)]
fn manual_path_accepts_spaces_and_symlinks_but_rejects_non_executables() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let root = temp_dir();
    std::fs::create_dir_all(&root).unwrap();
    let binary = root.join("custom cli wrapper");
    std::fs::write(&binary, "#!/bin/sh\nexec /usr/bin/env true\n").unwrap();
    std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755)).unwrap();
    let alias = root.join("selected cli");
    symlink(&binary, &alias).unwrap();
    let settings = HarnessSettings {
        manual_executable_paths: std::collections::BTreeMap::from([(
            "codex".into(),
            alias.to_string_lossy().into_owned(),
        )]),
        ..HarnessSettings::default()
    };
    assert_eq!(
        manual_executable_path_from(&settings, "codex").unwrap(),
        Some(binary.canonicalize().unwrap())
    );

    let non_executable = root.join("plain file");
    std::fs::write(&non_executable, "not executable").unwrap();
    let invalid = HarnessSettings {
        manual_executable_paths: std::collections::BTreeMap::from([(
            "codex".into(),
            non_executable.display().to_string(),
        )]),
        ..HarnessSettings::default()
    };
    assert!(manual_executable_path_from(&invalid, "codex").is_err());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn missing_manual_entry_leaves_automatic_discovery_available() {
    assert_eq!(
        manual_executable_path_from(&HarnessSettings::default(), "pi").unwrap(),
        None
    );
}

#[test]
#[cfg(unix)]
fn manual_path_rejects_relative_executable_paths() {
    use std::os::unix::fs::PermissionsExt;

    let root = temp_dir();
    std::fs::create_dir_all(&root).unwrap();
    let binary = root.join("relative-cli");
    std::fs::write(&binary, "#!/bin/sh\nexit 0\n").unwrap();
    std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755)).unwrap();
    let settings = HarnessSettings {
        manual_executable_paths: std::collections::BTreeMap::from([(
            "codex".into(),
            "relative-cli".into(),
        )]),
        ..HarnessSettings::default()
    };

    let error = manual_executable_path_from(&settings, "codex").unwrap_err();

    assert!(error.detail().contains("must be absolute"));
    std::fs::remove_dir_all(root).unwrap();
}

#[cfg(unix)]
#[test]
fn manual_selection_wins_when_multiple_installations_exist() {
    use std::os::unix::fs::PermissionsExt;

    let root = temp_dir();
    std::fs::create_dir_all(&root).unwrap();
    let old = root.join("codex-v1");
    let selected = root.join("codex-v2");
    for binary in [&old, &selected] {
        std::fs::write(binary, "#!/bin/sh\nexit 0\n").unwrap();
        std::fs::set_permissions(binary, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let settings = HarnessSettings {
        manual_executable_paths: std::collections::BTreeMap::from([(
            "codex".into(),
            selected.display().to_string(),
        )]),
        ..HarnessSettings::default()
    };
    assert_eq!(
        manual_executable_path_from(&settings, "codex").unwrap(),
        Some(selected)
    );
    std::fs::remove_dir_all(root).unwrap();
}
