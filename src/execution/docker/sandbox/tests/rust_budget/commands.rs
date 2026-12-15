use super::*;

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
        "CARGO_BUILD_JOBS=1",
    ] {
        assert!(env.iter().any(|entry| entry == expected));
    }

    for (memory_bytes, expected_jobs, expected_incremental) in [
        (
            8 * 1024 * 1024 * 1024,
            "CARGO_BUILD_JOBS=1",
            "CARGO_INCREMENTAL=0",
        ),
        (
            9 * 1024 * 1024 * 1024,
            "CARGO_BUILD_JOBS=2",
            "CARGO_INCREMENTAL=1",
        ),
    ] {
        let mut request = implementation_request.clone();
        request.resource_budget.memory_bytes = memory_bytes;
        request.policy = ExecutionPolicyV1::for_mode(
            ExecutionModeV1::Implementation,
            request.resource_budget.clone(),
            BTreeSet::new(),
        )
        .unwrap()
        .without_scoped_workspace_write();
        let body = create_body(&request, &workspace, &identity(), &rust).unwrap();
        let env = body.env.unwrap();
        assert!(env.iter().any(|entry| entry == expected_jobs));
        assert!(env.iter().any(|entry| entry == expected_incremental));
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

#[test]
fn report_offline_rust_parser_accepts_only_the_two_canonical_shapes() {
    use crate::execution::docker::sandbox::is_report_offline_rust_command as accepts;

    for command in [
        "cargo check --locked --offline --tests",
        "cargo +1.98.1 check --locked --offline --tests",
        "cargo test --locked --offline --lib issue_42::test_case",
        "cargo +1.98.1 test --locked --offline --lib 42_case",
    ] {
        assert!(accepts(command), "rejected {command}");
    }
    for command in [
        "cargo +stable check --locked --offline --tests",
        "cargo check --locked --offline --tests --all-targets",
        "cargo test --locked --offline --lib --ignored",
        "cargo test --locked --offline --lib one two",
        "cargo test --locked --offline --lib test-name",
        "cargo test --offline --locked --lib case",
        "cargo test --locked --offline --lib case; true",
        "cargo test --locked --offline --lib case -- --exact",
    ] {
        assert!(!accepts(command), "accepted {command}");
    }
}
