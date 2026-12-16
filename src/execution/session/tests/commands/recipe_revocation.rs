use super::*;

#[test]
fn revoked_local_recipe_is_rechecked_after_capacity_rejection() {
    use crate::{
        artifacts::planning_store::{PlanningStore, StoreMode},
        project_runtime::{
            AppSurface, AppTargetV1, ExecutionRecipeV1, NetworkRequirement,
            ProjectCapabilityManifestV1, ProjectRuntimeStore, RecipeSource, RuntimeOperation,
            TargetCapabilityState,
        },
    };

    let repository = tempfile::tempdir().unwrap();
    let private_state = tempfile::tempdir().unwrap();
    let operator_home = tempfile::tempdir().unwrap();
    let _home = crate::test_support::KooladeHomeGuard::set(operator_home.path());
    let workspace = WorkspaceRef {
        project_id: "00000000-0000-4000-8000-000000000011".into(),
        task_id: "00000000-0000-4000-8000-000000000012".into(),
        source_sha: "a".repeat(40),
    };
    let _approval_cleanup =
        crate::persistence::runtime_target_approvals::WorkspaceCleanup::new(&workspace.project_id);
    assert!(
        std::process::Command::new("git")
            .args(["init", "--quiet"])
            .current_dir(repository.path())
            .status()
            .unwrap()
            .success()
    );
    let planning = PlanningStore::new(
        uuid::Uuid::parse_str(&workspace.project_id).unwrap(),
        private_state.path(),
        StoreMode::ManagedLocal,
    );
    let runtime = ProjectRuntimeStore::new(&planning);
    let approval_proof = crate::ui::layout::RuntimeTargetApprovalProof::for_test();
    let recipe = ExecutionRecipeV1 {
        schema_version: 1,
        recipe_id: "web-build".into(),
        source: RecipeSource::UserApproved,
        working_directory_relative: ".".into(),
        executable_id: "npm".into(),
        argv: vec!["run".into(), "build".into()],
        allowed_env_keys: Vec::new(),
        allowed_output_paths: vec!["dist".into()],
        timeout_seconds: 60,
        expected_exit_codes: vec![0],
        expected_artifacts: vec!["dist/index.html".into()],
        cache_scope: None,
        prerequisite_tool_ids: Vec::new(),
        network_requirement: NetworkRequirement::Denied,
        evidence_refs: vec![format!("user-approval:{}", approval_proof.receipt_uid())],
    };
    runtime
        .save_manifest(
            &ProjectCapabilityManifestV1 {
                schema_version: 1,
                workspace_id: workspace.project_id.clone(),
                repository_id: "repo-main".into(),
                source_sha: workspace.source_sha.clone(),
                detected_languages: Vec::new(),
                frameworks: Vec::new(),
                candidate_targets: vec![AppTargetV1 {
                    target_id: "web".into(),
                    owning_task_id: workspace.task_id.clone(),
                    repository_id: "repo-main".into(),
                    app_surface: AppSurface::Web,
                    project_relative_root: "apps/web".into(),
                    build_recipe_ref: None,
                    test_recipe_refs: Vec::new(),
                    start_recipe_ref: None,
                    readiness_probe_ref: None,
                    artifact_spec_ref: None,
                    fixture_ref: None,
                    required_dependencies: Vec::new(),
                    supported_driver_ids: Vec::new(),
                    port_needs: Vec::new(),
                    environment_policy_ref: "env-policy".into(),
                    capability_state: TargetCapabilityState::ReadyButUntested,
                }],
                selected_target_id: Some("web".into()),
                target_capabilities: vec![TargetCapabilityState::ReadyButUntested],
                recipes: Vec::new(),
                readiness_probes: Default::default(),
                artifact_specs: Default::default(),
                confidence: 100,
                evidence_refs: Vec::new(),
                user_overrides: Vec::new(),
                revision: 0,
            },
            0,
        )
        .unwrap();
    let approved = runtime
        .approve_recipe_and_save("web", RuntimeOperation::Build, recipe, approval_proof, 1)
        .unwrap();
    let target = &approved.candidate_targets[0];
    let recipe = approved
        .user_overrides
        .iter()
        .find(|item| item.recipe_id == "web-build")
        .unwrap();
    let binding = ProjectRuntimeStore::user_recipe_approval_binding(
        &approved,
        target,
        RuntimeOperation::Build,
        recipe,
    )
    .unwrap();

    let backend = backend();
    *backend.start_error.lock().unwrap() = Some(ExecutionError::new(
        ExecutionErrorKind::EnvironmentUnavailable,
        crate::execution::errors::LOCAL_START_CAPACITY_REJECTION,
        true,
    ));
    *backend.start_hook.lock().unwrap() = Some(Box::new(move || {
        crate::persistence::runtime_target_approvals::revoke(&binding).unwrap();
    }));
    let session = ExecutionSession::new(
        backend.clone(),
        workspace,
        ExecutionTarget::local(),
        ExecutionModeV1::Verification,
        format!("sha256:{}", "b".repeat(64)),
        ResourceBudgetV1 {
            cpu_millis: 1_000,
            memory_bytes: 1024 * 1024 * 1024,
            process_count: 32,
            temporary_disk_bytes: 1024 * 1024 * 1024,
            output_bytes: 1024 * 1024,
        },
    )
    .unwrap();
    let workspace_recipe = ExecutionRecipeV1 {
        working_directory_relative: "apps/web".into(),
        allowed_output_paths: vec!["apps/web/dist".into()],
        expected_artifacts: vec!["apps/web/dist/index.html".into()],
        ..recipe.clone()
    };

    let error = session
        .run_scoped_recipe(&runtime, "web", &workspace_recipe, "apps/web")
        .unwrap_err();

    assert_eq!(error.kind, ExecutionErrorKind::PolicyDenied);
    assert!(error.message.contains("no matching local approval"));
    assert_eq!(backend.start_calls.load(Ordering::SeqCst), 1);
    assert!(backend.workspace_released.load(Ordering::Acquire));
}
