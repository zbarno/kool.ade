use super::*;
use crate::execution::docker::sandbox::uses_bounded_rust_build;

#[path = "rust_budget/doc_tmpdir.rs"]
mod doc_tmpdir;
#[path = "rust_budget/fetch_tmpfs.rs"]
mod fetch_tmpfs;
#[path = "rust_budget/nextest_scratch.rs"]
mod nextest_scratch;
#[path = "rust_budget/swap.rs"]
mod swap;

pub(super) fn selected_image_profile(profile: RuntimeProfile) -> SelectedImage {
    ImageLock::bundled()
        .unwrap()
        .select(profile, "amd64")
        .unwrap()
}

pub(super) fn request_for_profile(
    mode: ExecutionModeV1,
    profile: RuntimeProfile,
    temporary_disk_bytes: u64,
) -> ExecutionRequestV1 {
    let selected = selected_image_profile(profile);
    let mut request = request(mode);
    request.image_digest = selected.digest;
    request.resource_budget.temporary_disk_bytes = temporary_disk_bytes;
    request.policy =
        ExecutionPolicyV1::for_mode(mode, request.resource_budget.clone(), BTreeSet::new())
            .unwrap()
            .without_scoped_workspace_write();
    request
}

fn tmpfs_size(options: &str) -> u64 {
    options
        .split(',')
        .find_map(|option| option.strip_prefix("size="))
        .unwrap()
        .parse()
        .unwrap()
}

fn broker_cargo_request(script: &str, argv: &[&str]) -> ExecutionRequestV1 {
    let mut request = request_for_profile(
        ExecutionModeV1::Implementation,
        RuntimeProfile::Rust,
        16 * 1024 * 1024,
    );
    request.argv = argv.iter().map(|arg| (*arg).into()).collect();
    request.stdin = Some(script.into());
    request
}

fn assert_default_rust_budget(request: &ExecutionRequestV1, workspace: &ValidatedWorkspace) {
    let body = create_body(
        request,
        workspace,
        &identity(),
        &selected_image_profile(RuntimeProfile::Rust),
    )
    .unwrap();
    let tmpfs = body.host_config.unwrap().tmpfs.unwrap();
    for target in [
        "/workspace",
        "/tmp",
        "/run",
        "/home/executor",
        "/run/koolade-runtime-qa",
    ] {
        assert_eq!(
            tmpfs_size(&tmpfs[target]),
            request.resource_budget.temporary_disk_bytes / 5
        );
    }
    assert!(body.env.unwrap().iter().all(|entry| {
        !entry.starts_with("CARGO_TARGET_DIR=")
            && !entry.starts_with("CARGO_PROFILE_")
            && !entry.starts_with("CARGO_INCREMENTAL=")
            && !entry.starts_with("CARGO_BUILD_JOBS=")
    }));
}

#[test]
fn rust_implementation_tmpfs_budget_is_page_aligned_and_stages_cargo_target() {
    let fixture = Fixture::new();
    let workspace = ValidatedWorkspace::inspect(&fixture.0).unwrap();
    let request = request_for_profile(
        ExecutionModeV1::Implementation,
        RuntimeProfile::Rust,
        16 * 1024 * 1024,
    );
    let mut request = request;
    request.argv = vec!["sh".into(), "-s".into()];
    request.stdin = Some("cargo test --locked --offline --lib issue_source".into());
    let body = create_body(
        &request,
        &workspace,
        &identity(),
        &selected_image_profile(RuntimeProfile::Rust),
    )
    .unwrap();
    let host = body.host_config.unwrap();
    assert_eq!(host.memory, Some(1024 * 1024 * 1024));
    assert_eq!(host.memory_swap, host.memory);
    assert_eq!(host.cpu_period, Some(100_000));
    assert_eq!(host.cpu_quota, Some(200_000));
    let tmpfs = host.tmpfs.unwrap();
    let sizes = [
        "/workspace",
        "/tmp",
        "/run",
        "/home/executor",
        "/run/koolade-runtime-qa",
    ]
    .map(|target| tmpfs_size(&tmpfs[target]));
    assert!(sizes.iter().all(|size| size % 65_536 == 0));
    assert!(sizes.iter().sum::<u64>() <= request.resource_budget.temporary_disk_bytes);
    assert!(sizes[0] * 100 / request.resource_budget.temporary_disk_bytes >= 15);
    assert!(sizes[0] * 100 / request.resource_budget.temporary_disk_bytes <= 16);
    assert!(sizes[3] * 100 / request.resource_budget.temporary_disk_bytes >= 19);
    assert!(sizes[3] * 100 / request.resource_budget.temporary_disk_bytes <= 20);
    assert!(sizes[4] * 100 / request.resource_budget.temporary_disk_bytes >= 59);
    assert!(sizes[4] * 100 / request.resource_budget.temporary_disk_bytes <= 60);
    assert!(tmpfs["/workspace"].contains("rw,exec,nosuid,nodev"));
    assert!(tmpfs["/tmp"].contains("rw,nosuid,nodev,noexec"));
    assert!(tmpfs["/run"].contains("rw,nosuid,nodev,noexec"));
    assert!(tmpfs["/home/executor"].contains("rw,nosuid,nodev,noexec"));
    assert!(tmpfs["/run/koolade-runtime-qa"].contains("rw,nosuid,nodev,exec,size="));
    let env = body.env.unwrap();
    assert!(
        env.iter()
            .any(|entry| entry == "CARGO_TARGET_DIR=/run/koolade-runtime-qa/cargo-target")
    );
}

#[test]
fn raw_implementation_clippy_uses_staged_target_without_adding_swap() {
    let fixture = Fixture::new();
    let workspace = ValidatedWorkspace::inspect(&fixture.0).unwrap();
    let mut request = request_for_profile(
        ExecutionModeV1::Implementation,
        RuntimeProfile::Rust,
        16 * 1024 * 1024,
    );
    request.argv = vec!["sh".into(), "-s".into()];
    request.stdin =
        Some("cargo +1.98.1 clippy --locked --offline --all-targets -- -D warnings".into());
    let body = create_body(
        &request,
        &workspace,
        &identity(),
        &selected_image_profile(RuntimeProfile::Rust),
    )
    .unwrap();
    let host = body.host_config.unwrap();
    assert_eq!(host.memory_swap, host.memory);
    assert!(
        body.env
            .unwrap()
            .contains(&"CARGO_TARGET_DIR=/run/koolade-runtime-qa/cargo-target".into())
    );
}

#[test]
fn implementation_clippy_bounded_build_match_rejects_near_misses() {
    let command = "cargo +1.98.1 clippy --locked --offline --all-targets -- -D warnings";
    let argv = vec!["sh".into(), "-s".into()];
    assert!(uses_bounded_rust_build(
        ExecutionModeV1::Implementation,
        &argv,
        Some(command)
    ));
    assert!(!uses_bounded_rust_build(
        ExecutionModeV1::Verification,
        &argv,
        Some(command)
    ));
    for script in [
        "cargo +1.98.1 clippy --locked --all-targets -- -D warnings",
        "cargo +1.98.1 clippy --locked --offline --all-targets",
        "cargo +1.98.1 clippy --locked --offline --all-targets -- -D warnings; true",
        "export KOOLADE_TASK_REPOSITORY=/workspace; /bin/sh -c 'cargo +1.98.1 clippy --locked --offline --all-targets -- -D warnings'",
        "cargo +1.98.1 clippy --locked --offline --all-targets -- -D warnings\ntrue",
    ] {
        assert!(!uses_bounded_rust_build(
            ExecutionModeV1::Implementation,
            &argv,
            Some(script)
        ));
    }
    assert!(!uses_bounded_rust_build(
        ExecutionModeV1::Implementation,
        &["/bin/sh".into(), "-s".into()],
        Some(command)
    ));
}

#[test]
fn report_offline_commands_get_bounded_verification_build_resources_only() {
    let argv = vec!["sh".into(), "-s".into()];
    for command in [
        "cargo check --locked --offline --tests",
        "cargo +1.98.1 check --locked --offline --tests",
        "cargo test --locked --offline --lib module::case_12",
        "cargo +1.98.1 test --locked --offline --lib module::case_12",
    ] {
        assert!(uses_bounded_rust_build(
            ExecutionModeV1::Verification,
            &argv,
            Some(command)
        ));
        assert!(
            uses_bounded_rust_build(ExecutionModeV1::Implementation, &argv, Some(command)),
            "existing implementation command was rejected: {command}"
        );
    }
    for command in [
        "cargo test --locked --offline --lib --ignored",
        "cargo test --locked --offline --lib module::case; true",
    ] {
        assert!(!uses_bounded_rust_build(
            ExecutionModeV1::Verification,
            &argv,
            Some(command)
        ));
    }
}

#[path = "rust_budget/commands.rs"]
mod commands;
