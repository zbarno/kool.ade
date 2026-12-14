use super::super::*;
use crate::execution::contract::{DependencyCacheEcosystemV1, DependencyCacheRefV1};
use crate::execution::docker::sandbox::{
    LocalBuildOptions, create_body_with_local_verification_swap,
};
use crate::execution::errors::ExecutionErrorKind;

#[test]
fn local_implementation_lib_test_swap_requires_exact_sandbox_request() {
    let fixture = Fixture::new();
    let workspace = ValidatedWorkspace::inspect(&fixture.0).unwrap();
    let image = selected_image_profile(RuntimeProfile::Rust);
    let mut request = request_for_profile(
        ExecutionModeV1::Implementation,
        RuntimeProfile::Rust,
        8 * 1024 * 1024 * 1024,
    );
    request.resource_budget.cpu_millis = 4000;
    request.resource_budget.memory_bytes = 8 * 1024 * 1024 * 1024;
    request.resource_budget.temporary_disk_bytes = 8 * 1024 * 1024 * 1024;
    request.resource_budget.process_count = 256;
    request.resource_budget.output_bytes = 8 * 1024 * 1024;
    request.destination_sha = Some("b".repeat(40));
    request.dependency_cache_refs = vec![DependencyCacheRefV1 {
        ecosystem: DependencyCacheEcosystemV1::Cargo,
        task_id: request.task_id.clone(),
        project_id: request.project_id.clone(),
        resolved_integrity: "sha256:synthetic-cargo-cache".into(),
        target_arch: "amd64".into(),
        target_id: "local".into(),
        manifest_sha256: "c".repeat(64),
        size_bytes: 1024,
    }];
    request.argv = vec!["sh".into(), "-s".into()];
    request.stdin = Some("cargo test --locked --offline --lib issue_source::tests".into());
    request.policy = ExecutionPolicyV1::for_mode(
        ExecutionModeV1::Implementation,
        request.resource_budget.clone(),
        BTreeSet::new(),
    )
    .unwrap()
    .without_scoped_workspace_write();
    let original_output_budget = request.resource_budget.output_bytes;
    let original_policy = request.policy.clone();
    let configured_budget = request.resource_budget.clone();
    let swap = 4096 * 1024 * 1024;
    let make_body = |request: &ExecutionRequestV1, private_root| {
        create_body_with_local_verification_swap(
            request,
            &workspace,
            &identity(),
            &image,
            None,
            private_root,
            LocalBuildOptions {
                stage_quality_tools: false,
                local_swap: Some((&configured_budget, swap)),
            },
        )
    };
    let body = make_body(&request, None).unwrap();
    assert_eq!(
        body.host_config.as_ref().unwrap().memory,
        Some(8 * 1024 * 1024 * 1024)
    );
    assert_eq!(
        body.host_config.as_ref().unwrap().memory_swap,
        Some(12 * 1024 * 1024 * 1024)
    );
    assert_eq!(
        body.host_config
            .as_ref()
            .unwrap()
            .storage_opt
            .as_ref()
            .unwrap()["size"],
        (8 * 1024 * 1024 * 1024_u64).to_string()
    );
    assert!(
        body.host_config
            .as_ref()
            .unwrap()
            .tmpfs
            .as_ref()
            .unwrap()
            .contains_key("/workspace")
    );

    let private_dir = tempfile::tempdir().unwrap();
    let canonical_private_root = private_dir.path().canonicalize().unwrap();
    for (argv, stdin, private_files_attached, private_root, narrower_policy) in [
        (
            vec!["sh", "-s"],
            "export KOOLADE_TASK_REPOSITORY=/workspace; export CARGO_BUILD_JOBS=1; /bin/sh -c 'cargo test --locked --offline --lib issue_source::tests'",
            false,
            false,
            false,
        ),
        (
            vec!["sh", "-s"],
            "cargo test --locked --offline --lib issue_source::tests; echo done",
            false,
            false,
            false,
        ),
        (
            vec!["sh", "-s"],
            "cargo test --locked --offline --lib issue_source::tests",
            true,
            false,
            false,
        ),
        (
            vec!["sh", "-s"],
            "cargo test --locked --offline --lib issue_source::tests",
            false,
            true,
            false,
        ),
        (
            vec!["sh", "-s"],
            "cargo test --locked --offline --lib issue_source::tests",
            false,
            false,
            true,
        ),
    ] {
        request.argv = argv.into_iter().map(str::to_owned).collect();
        request.stdin = Some(stdin.into());
        request.private_files_attached = private_files_attached;
        if narrower_policy {
            let mut broader_limits = request.resource_budget.clone();
            broader_limits.output_bytes *= 2;
            let broader_policy = ExecutionPolicyV1::for_mode(
                ExecutionModeV1::Implementation,
                broader_limits,
                BTreeSet::new(),
            )
            .unwrap()
            .without_scoped_workspace_write();
            let mut narrower_limits = request.resource_budget.clone();
            narrower_limits.output_bytes += request.resource_budget.output_bytes / 2;
            let narrower_ceiling = ExecutionPolicyV1::for_mode(
                ExecutionModeV1::Implementation,
                narrower_limits,
                BTreeSet::new(),
            )
            .unwrap()
            .without_scoped_workspace_write();
            request.policy = broader_policy.restrict_to(&narrower_ceiling).unwrap();
            assert_eq!(
                request.policy.resource_limits().output_bytes,
                request.resource_budget.output_bytes + request.resource_budget.output_bytes / 2
            );
            request.policy.validate_request(&request).unwrap();
        }
        let body = make_body(
            &request,
            private_root.then_some(canonical_private_root.as_path()),
        )
        .unwrap();
        assert_eq!(
            body.host_config.unwrap().memory_swap,
            Some(request.resource_budget.memory_bytes as i64)
        );
        request.private_files_attached = false;
        request.policy = original_policy.clone();
    }
    request.stdin = Some("cargo test --locked --offline --lib issue_source::tests".into());
    request.argv = vec!["sh".into(), "-c".into()];
    let error = make_body(&request, None).unwrap_err();
    assert_eq!(error.kind, ExecutionErrorKind::PolicyDenied);
    request.argv = vec!["sh".into(), "-s".into()];
    request.environment_allowlist.insert("HOME".into());
    let error = create_body_with_local_verification_swap(
        &request,
        &workspace,
        &identity(),
        &image,
        None,
        None,
        LocalBuildOptions {
            stage_quality_tools: false,
            local_swap: Some((&request.resource_budget, swap)),
        },
    )
    .unwrap_err();
    assert_eq!(error.kind, ExecutionErrorKind::PolicyDenied);
    request.environment_allowlist.clear();
    request.allowed_service_ports.insert(8080);
    let error = create_body_with_local_verification_swap(
        &request,
        &workspace,
        &identity(),
        &image,
        None,
        None,
        LocalBuildOptions {
            stage_quality_tools: false,
            local_swap: Some((&request.resource_budget, swap)),
        },
    )
    .unwrap_err();
    assert_eq!(error.kind, ExecutionErrorKind::PolicyDenied);
    request.allowed_service_ports.clear();
    let worker_id = uuid::Uuid::new_v4().hyphenated().to_string();
    request.target = crate::execution::contract::ExecutionTarget::remote(worker_id.clone());
    request.dependency_cache_refs[0].target_id = worker_id;
    let body = make_body(&request, None).unwrap();
    assert_eq!(
        body.host_config.unwrap().memory_swap,
        Some(request.resource_budget.memory_bytes as i64)
    );
    request.target = crate::execution::contract::ExecutionTarget::local();
    request.dependency_cache_refs[0].target_id = "local".into();
    request.working_directory_relative = "nested".into();
    let body = make_body(&request, None).unwrap();
    assert_eq!(
        body.host_config.unwrap().memory_swap,
        Some(request.resource_budget.memory_bytes as i64)
    );
    request.working_directory_relative = ".".into();
    let controller_id = uuid::Uuid::new_v4().hyphenated().to_string();
    request.controller_target_id = Some(controller_id.clone());
    request.dependency_cache_refs[0].target_id = controller_id;
    let body = make_body(&request, None).unwrap();
    assert_eq!(
        body.host_config.unwrap().memory_swap,
        Some(request.resource_budget.memory_bytes as i64)
    );
    request.controller_target_id = None;
    request.dependency_cache_refs[0].target_id = "local".into();
    request.resource_budget.output_bytes /= 2;
    request.policy = ExecutionPolicyV1::for_mode(
        ExecutionModeV1::Implementation,
        request.resource_budget.clone(),
        BTreeSet::new(),
    )
    .unwrap()
    .without_scoped_workspace_write();
    let body = make_body(&request, None).unwrap();
    assert_eq!(
        body.host_config.unwrap().memory_swap,
        Some(request.resource_budget.memory_bytes as i64)
    );
    request.resource_budget.output_bytes = original_output_budget;
    request.policy = original_policy;
    request.working_directory_relative = ".".into();
    request.dependency_cache_refs[0].ecosystem = DependencyCacheEcosystemV1::Npm;
    let body = make_body(&request, None).unwrap();
    assert_eq!(
        body.host_config.unwrap().memory_swap,
        Some(request.resource_budget.memory_bytes as i64)
    );
}
