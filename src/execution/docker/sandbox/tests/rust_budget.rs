use super::*;

#[path = "rust_budget/doc_tmpdir.rs"]
mod doc_tmpdir;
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
fn locked_rust_verification_uses_bounded_tmpfs_and_one_build_job() {
    let fixture = Fixture::new();
    let workspace = ValidatedWorkspace::inspect(&fixture.0).unwrap();
    let mut request = request_for_profile(
        ExecutionModeV1::Verification,
        RuntimeProfile::Rust,
        4 * 1024 * 1024 * 1024,
    );
    request.argv = vec!["sh".into(), "-s".into()];
    request.stdin = Some("cargo +1.98.1 clippy --locked --all-targets -- -D warnings".into());
    let body = create_body(
        &request,
        &workspace,
        &identity(),
        &selected_image_profile(RuntimeProfile::Rust),
    )
    .unwrap();
    let host = body.host_config.unwrap();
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
    let env = body.env.unwrap();
    assert!(env.contains(&"CARGO_BUILD_JOBS=1".into()));
    assert!(env.contains(&"CARGO_TARGET_DIR=/run/koolade-runtime-qa/cargo-target".into()));
}

#[test]
fn other_verification_commands_keep_the_default_rust_tmpfs_and_jobs() {
    let fixture = Fixture::new();
    let workspace = ValidatedWorkspace::inspect(&fixture.0).unwrap();
    let mut request = request_for_profile(
        ExecutionModeV1::Verification,
        RuntimeProfile::Rust,
        4 * 1024 * 1024 * 1024,
    );
    request.argv = vec!["sh".into(), "-s".into()];
    request.stdin = Some("cargo +1.98.1 test --locked --all-targets".into());
    let body = create_body(
        &request,
        &workspace,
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
    let env = body.env.unwrap();
    assert!(
        env.iter()
            .all(|entry| !entry.starts_with("CARGO_BUILD_JOBS="))
    );
    assert!(
        env.iter()
            .all(|entry| !entry.starts_with("CARGO_TARGET_DIR="))
    );
}

#[test]
fn rust_implementation_cargo_defaults_are_scoped_to_that_mode_and_profile() {
    let fixture = Fixture::new();
    let workspace = ValidatedWorkspace::inspect(&fixture.0).unwrap();
    let rust = selected_image_profile(RuntimeProfile::Rust);
    let implementation_request = broker_cargo_request(
        "cargo test --locked --offline --lib issue_source",
        &["sh", "-s"],
    );
    let implementation =
        create_body(&implementation_request, &workspace, &identity(), &rust).unwrap();
    let env = implementation.env.unwrap();
    for expected in [
        "CARGO_PROFILE_DEV_DEBUG=0",
        "CARGO_PROFILE_TEST_DEBUG=0",
        "CARGO_INCREMENTAL=0",
        "CARGO_BUILD_JOBS=2",
    ] {
        assert!(env.iter().any(|entry| entry == expected));
    }

    for (mode, profile) in [
        (ExecutionModeV1::PlanningReadOnly, RuntimeProfile::Rust),
        (ExecutionModeV1::Implementation, RuntimeProfile::General),
    ] {
        let body = create_body(
            &request_for_profile(mode, profile, 1024 * 1024 * 1024),
            &workspace,
            &identity(),
            &selected_image_profile(profile),
        )
        .unwrap();
        assert!(
            body.env
                .unwrap()
                .iter()
                .all(|entry| !entry.starts_with("CARGO_PROFILE_")
                    && !entry.starts_with("CARGO_INCREMENTAL=")
                    && !entry.starts_with("CARGO_BUILD_JOBS="))
        );
    }

    let mut private_request = request_for_profile(
        ExecutionModeV1::Implementation,
        RuntimeProfile::Rust,
        1024 * 1024 * 1024,
    );
    private_request.private_files_attached = true;
    let private_body = create_body(&private_request, &workspace, &identity(), &rust).unwrap();
    assert!(
        private_body
            .env
            .unwrap()
            .iter()
            .all(|entry| !entry.starts_with("CARGO_TARGET_DIR=")
                && !entry.starts_with("CARGO_PROFILE_")
                && !entry.starts_with("CARGO_INCREMENTAL=")
                && !entry.starts_with("CARGO_BUILD_JOBS="))
    );
}

#[test]
fn rust_target_budget_requires_one_plain_broker_cargo_test_or_check() {
    let fixture = Fixture::new();
    let workspace = ValidatedWorkspace::inspect(&fixture.0).unwrap();
    for (script, argv) in [
        ("cargo test --locked", vec!["sh", "-s"]),
        (
            "cargo +1.98.1 check --locked --offline --lib",
            vec!["sh", "-s"],
        ),
        ("cargo check --locked --offline --tests", vec!["sh", "-s"]),
        (
            "cargo test --locked --offline --lib issue_source",
            vec!["sh", "-s"],
        ),
        (
            "cargo nextest run --locked --offline --lib issue_intake",
            vec!["sh", "-s"],
        ),
        (
            "export KOOLADE_TASK_REPOSITORY=/workspace; /bin/sh -c 'cargo test --locked --offline --lib issue_source'",
            vec!["sh", "-s"],
        ),
    ] {
        let request = broker_cargo_request(script, &argv);
        let body = create_body(
            &request,
            &workspace,
            &identity(),
            &selected_image_profile(RuntimeProfile::Rust),
        )
        .unwrap();
        assert!(
            body.env
                .unwrap()
                .iter()
                .any(|entry| { entry == "CARGO_TARGET_DIR=/run/koolade-runtime-qa/cargo-target" })
        );
    }

    for script in [
        "cargo build --locked",
        "cargo test --locked && ./target/debug/app",
        "cargo test --locked\ncargo check --locked",
        "CARGO_TARGET_DIR=/tmp/out cargo test --locked",
        "cargo test --locked --target-dir /tmp/out",
        "cargo test --locked --lib issue_source; echo done",
        "cargo test --lib --locked",
        "cargo check --locked --offline --tests --lib",
        "cargo check --locked --offline --tests --tests",
        "cargo check --locked --offline --tests test_filter",
    ] {
        assert_default_rust_budget(&broker_cargo_request(script, &["sh", "-s"]), &workspace);
    }
    let mut no_stdin = broker_cargo_request("cargo test --locked", &["sh", "-s"]);
    no_stdin.stdin = None;
    for invalid in [
        broker_cargo_request("cargo test --locked", &["/bin/sh", "-s"]),
        broker_cargo_request("cargo test --locked", &["cargo", "test", "--locked"]),
        no_stdin,
    ] {
        assert!(
            invalid
                .validate_at(crate::execution::docker::sandbox::now_unix_ms())
                .is_err()
        );
        assert!(
            create_body(
                &invalid,
                &workspace,
                &identity(),
                &selected_image_profile(RuntimeProfile::Rust),
            )
            .is_err()
        );
    }
    let non_shell = request_for_profile(
        ExecutionModeV1::Implementation,
        RuntimeProfile::Rust,
        16 * 1024 * 1024,
    );
    assert_default_rust_budget(&non_shell, &workspace);
}

#[test]
fn bounded_cargo_script_recognizer_rejects_inspection_and_composed_commands() {
    use crate::execution::docker::sandbox::uses_bounded_cargo_script;
    for script in [
        "cargo test --locked",
        "cargo +1.98.1 check --locked --offline --lib",
        "cargo check --locked --offline --tests",
        "cargo nextest run --locked --offline --lib",
        "cargo +1.98.1 nextest run --locked --lib issue_intake",
        "cargo nextest run --locked --all-targets --no-fail-fast",
        "cargo +1.98.1 nextest run --locked --offline --all-targets --no-fail-fast",
        "export KOOLADE_TASK_REPOSITORY=/workspace; export CARGO_BUILD_JOBS=1; /bin/sh -c 'cargo test --locked --offline --lib issue_source'",
        "export KOOLADE_TASK_REPOSITORY=/workspace; /bin/sh -c 'cargo test --locked --offline --lib issue_source'",
    ] {
        assert!(uses_bounded_cargo_script(Some(script)));
    }
    for script in [
        "cargo build --locked",
        "cargo test --locked && echo done",
        "cargo test --lib --locked",
        "cargo check --locked --offline --tests --lib",
        "cargo check --locked --offline --tests --tests",
        "cargo check --locked --offline --tests test_filter",
        "cargo nextest run --lib --locked",
        "cargo nextest run --locked --lib issue::intake",
        "cargo nextest run --locked --lib issue-intake",
        "cargo nextest run --locked --lib issue_intake extra",
        "cargo nextest run --locked --all-targets",
        "cargo nextest run --locked --all-targets --no-fail-fast --offline",
        "cargo +stable nextest run --locked --offline --lib issue_intake",
        "cargo nextest run --locked --offline --lib issue_intake --no-fail-fast",
        "export KOOLADE_TASK_REPOSITORY=/tmp; export CARGO_BUILD_JOBS=1; /bin/sh -c 'cargo test --locked --offline --lib issue_source'",
        "export KOOLADE_TASK_REPOSITORY=/workspace; export CARGO_BUILD_JOBS=2; /bin/sh -c 'cargo test --locked --offline --lib issue_source'",
        "export KOOLADE_TASK_REPOSITORY=/workspace; export CARGO_BUILD_JOBS=1; sh -c 'cargo test --locked --offline --lib issue_source'",
        "export KOOLADE_TASK_REPOSITORY=/workspace; export CARGO_BUILD_JOBS=1; /bin/sh -c 'cargo test --locked --offline --lib issue_source'; echo done",
        "export KOOLADE_TASK_REPOSITORY=/workspace; export CARGO_BUILD_JOBS=1; /bin/sh -c 'cargo test --locked --offline --lib issue_source' >result.txt",
        "export KOOLADE_TASK_REPOSITORY=/tmp; /bin/sh -c 'cargo test --locked --offline --lib issue_source'",
        "export KOOLADE_TASK_REPOSITORY=/workspace; /bin/sh -c 'cargo test --locked --offline --lib issue_source && echo done'",
        "export KOOLADE_TASK_REPOSITORY=/workspace; /bin/sh -c 'cargo test --locked --offline --lib issue_source' >result.txt",
        "export KOOLADE_TASK_REPOSITORY=/workspace; /bin/sh -c 'cargo test --locked --offline --lib issue_source; echo done'",
    ] {
        assert!(!uses_bounded_cargo_script(Some(script)));
    }
    assert!(!uses_bounded_cargo_script(None));
}
