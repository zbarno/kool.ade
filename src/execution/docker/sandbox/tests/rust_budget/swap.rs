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
fn report_offline_commands_use_opted_in_verification_budget_and_swap_only_when_exact() {
    let fixture = Fixture::new();
    let workspace = ValidatedWorkspace::inspect(&fixture.0).unwrap();
    let image = selected_image_profile(RuntimeProfile::Rust);
    let mut request = request_for_profile(
        ExecutionModeV1::Verification,
        RuntimeProfile::Rust,
        4 * 1024 * 1024 * 1024,
    );
    request.argv = vec!["sh".into(), "-s".into()];
    request.resource_budget.memory_bytes = 8192 * 1024 * 1024;
    request.policy = ExecutionPolicyV1::for_mode(
        ExecutionModeV1::Verification,
        request.resource_budget.clone(),
        BTreeSet::new(),
    )
    .unwrap()
    .without_scoped_workspace_write();
    let swap_bytes = 1024 * 1024 * 1024;
    let configured_budget = request.resource_budget.clone();
    let local_build = || LocalBuildOptions {
        stage_quality_tools: false,
        local_swap: Some((&configured_budget, swap_bytes)),
    };

    for command in [
        "cargo check --locked --offline --tests",
        "cargo +1.98.1 check --locked --offline --tests",
        "cargo test --locked --offline --lib module::case_12",
        "cargo +1.98.1 test --locked --offline --lib module::case_12",
    ] {
        request.stdin = Some(command.into());
        let body = create_body_with_local_verification_swap(
            &request,
            &workspace,
            &identity(),
            &image,
            None,
            None,
            local_build(),
        )
        .unwrap();
        let host = body.host_config.as_ref().unwrap();
        assert_eq!(host.memory, Some(8192 * 1024 * 1024));
        assert_eq!(host.memory_swap, Some(9 * 1024 * 1024 * 1024));
        assert_eq!(
            body.env
                .as_ref()
                .unwrap()
                .iter()
                .find(|value| value.starts_with("CARGO_TARGET_DIR="))
                .map(String::as_str),
            Some("CARGO_TARGET_DIR=/run/koolade-runtime-qa/cargo-target")
        );
    }

    for command in [
        "cargo check --locked --offline --tests --all-targets",
        "cargo test --locked --offline --lib --ignored",
        "cargo test --locked --offline --lib first second",
        "cargo test --locked --offline --lib module::bad-filter",
        "cargo test --locked --offline --lib module::case_12; true",
    ] {
        request.stdin = Some(command.into());
        let body = create_body_with_local_verification_swap(
            &request,
            &workspace,
            &identity(),
            &image,
            None,
            None,
            local_build(),
        )
        .unwrap();
        let host = body.host_config.as_ref().unwrap();
        assert_eq!(host.memory, Some(8192 * 1024 * 1024));
        assert_eq!(host.memory_swap, host.memory);
        assert_eq!(
            host.storage_opt.as_ref().unwrap()["size"],
            request.resource_budget.temporary_disk_bytes.to_string()
        );
        assert!(
            body.env
                .as_ref()
                .unwrap()
                .contains(&"CARGO_NET_OFFLINE=true".into())
        );
        assert!(
            body.env
                .as_ref()
                .unwrap()
                .iter()
                .all(|value| !value.starts_with("CARGO_TARGET_DIR="))
        );
    }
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
