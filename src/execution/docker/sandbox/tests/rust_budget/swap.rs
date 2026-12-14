use super::*;
use crate::execution::docker::sandbox::{
    LocalBuildOptions, create_body_with_local_verification_swap,
};
#[path = "swap/lib_test.rs"]
mod lib_test;

#[test]
fn local_verification_swap_requires_exact_opted_in_default_policy_and_staged_target() {
    let fixture = Fixture::new();
    let workspace = ValidatedWorkspace::inspect(&fixture.0).unwrap();
    let image = selected_image_profile(RuntimeProfile::Rust);
    let mut request = request_for_profile(
        ExecutionModeV1::Verification,
        RuntimeProfile::Rust,
        4 * 1024 * 1024 * 1024,
    );
    request.argv = vec!["sh".into(), "-s".into()];
    request.stdin = Some("cargo +1.98.1 test --locked --doc".into());
    request.resource_budget.memory_bytes = 8192 * 1024 * 1024;
    request.policy = ExecutionPolicyV1::for_mode(
        ExecutionModeV1::Verification,
        request.resource_budget.clone(),
        BTreeSet::new(),
    )
    .unwrap()
    .without_scoped_workspace_write();
    let swap_bytes = 2048 * 1024 * 1024;
    let body = create_body_with_local_verification_swap(
        &request,
        &workspace,
        &identity(),
        &image,
        None,
        None,
        LocalBuildOptions {
            stage_quality_tools: false,
            local_swap: Some((&request.resource_budget, swap_bytes)),
        },
    )
    .unwrap();
    let host = body.host_config.unwrap();
    assert_eq!(host.memory, Some(8192 * 1024 * 1024));
    assert_eq!(host.memory_swap, Some(10 * 1024 * 1024 * 1024));

    let body = create_body_with_local_verification_swap(
        &request,
        &workspace,
        &identity(),
        &image,
        None,
        None,
        LocalBuildOptions {
            stage_quality_tools: false,
            local_swap: Some((&ResourceBudgetV1::default(), swap_bytes)),
        },
    )
    .unwrap();
    assert_eq!(
        body.host_config.unwrap().memory_swap,
        Some(request.resource_budget.memory_bytes as i64)
    );

    request.stdin = Some("cargo +1.98.1 test --locked --all-targets".into());
    let body = create_body_with_local_verification_swap(
        &request,
        &workspace,
        &identity(),
        &image,
        None,
        None,
        LocalBuildOptions {
            stage_quality_tools: false,
            local_swap: Some((&request.resource_budget, swap_bytes)),
        },
    )
    .unwrap();
    assert_eq!(
        body.host_config.unwrap().memory_swap,
        Some(request.resource_budget.memory_bytes as i64)
    );
}

#[test]
fn local_verification_swap_is_disabled_with_private_files_root_and_attachment() {
    let fixture = Fixture::new();
    let workspace = ValidatedWorkspace::inspect(&fixture.0).unwrap();
    let image = selected_image_profile(RuntimeProfile::Rust);
    let mut request = request_for_profile(
        ExecutionModeV1::Verification,
        RuntimeProfile::Rust,
        4 * 1024 * 1024 * 1024,
    );
    request.argv = vec!["sh".into(), "-s".into()];
    request.stdin = Some("cargo +1.98.1 test --locked --doc".into());
    request.resource_budget.memory_bytes = 8 * 1024 * 1024 * 1024;
    request.policy = ExecutionPolicyV1::for_mode(
        ExecutionModeV1::Verification,
        request.resource_budget.clone(),
        BTreeSet::new(),
    )
    .unwrap()
    .without_scoped_workspace_write();
    let private_files_root = tempfile::tempdir().unwrap();
    let swap_bytes = 2 * 1024 * 1024 * 1024;

    let body = create_body_with_local_verification_swap(
        &request,
        &workspace,
        &identity(),
        &image,
        None,
        Some(private_files_root.path()),
        LocalBuildOptions {
            stage_quality_tools: false,
            local_swap: Some((&request.resource_budget, swap_bytes)),
        },
    )
    .unwrap();
    assert_eq!(
        body.host_config.unwrap().memory_swap,
        Some(request.resource_budget.memory_bytes as i64)
    );

    request.private_files_attached = true;
    let body = create_body_with_local_verification_swap(
        &request,
        &workspace,
        &identity(),
        &image,
        None,
        None,
        LocalBuildOptions {
            stage_quality_tools: false,
            local_swap: Some((&request.resource_budget, swap_bytes)),
        },
    )
    .unwrap();
    assert_eq!(
        body.host_config.unwrap().memory_swap,
        Some(request.resource_budget.memory_bytes as i64)
    );
}
