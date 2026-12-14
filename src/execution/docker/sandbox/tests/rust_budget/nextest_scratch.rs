use super::*;
use crate::execution::errors::ExecutionErrorKind;

#[test]
fn locked_rust_verification_uses_bounded_tmpfs_and_one_build_job() {
    let fixture = Fixture::new();
    let workspace = ValidatedWorkspace::inspect(&fixture.0).unwrap();
    let mut request = request_for_profile(
        ExecutionModeV1::Verification,
        RuntimeProfile::Rust,
        8 * 1024 * 1024 * 1024,
    );
    request.argv = vec!["sh".into(), "-s".into()];
    request.stdin = Some("cargo +1.98.1 nextest run --locked --all-targets --no-fail-fast".into());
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
    let scratch = tmpfs_size(&tmpfs["/t"]);
    assert!(sizes.iter().all(|size| size % 65_536 == 0));
    assert_eq!(scratch % 65_536, 0);
    let total = sizes.iter().sum::<u64>() + scratch;
    assert!(total <= request.resource_budget.temporary_disk_bytes);
    assert!(total >= request.resource_budget.temporary_disk_bytes - 5 * 65_536);
    assert_eq!(sizes[0], (131_072_u64 * 4 / 100) * 65_536);
    assert_eq!(sizes[1], (131_072_u64 / 100) * 65_536);
    assert_eq!(sizes[2], (131_072_u64 / 100) * 65_536);
    assert_eq!(sizes[3], (131_072_u64 * 15 / 100) * 65_536);
    assert_eq!(sizes[4], (131_072_u64 * 52 / 100) * 65_536);
    assert_eq!(scratch, (131_072_u64 * 27 / 100) * 65_536);
    assert_eq!(
        tmpfs["/home/executor"],
        format!(
            "rw,nosuid,nodev,noexec,size={},uid=10001,gid=10001,mode=0700",
            sizes[3]
        )
    );
    assert!(tmpfs["/workspace"].contains("rw,exec,nosuid,nodev"));
    assert!(tmpfs["/tmp"].contains("rw,nosuid,nodev,noexec"));
    assert!(tmpfs["/run"].contains("rw,nosuid,nodev,noexec"));
    assert!(tmpfs["/t"].contains("rw,nosuid,nodev,exec,size="));
    assert!(tmpfs["/t"].contains("uid=10001,gid=10001,mode=0700"));
    let env = body.env.unwrap();
    assert!(env.contains(&"CARGO_BUILD_JOBS=1".into()));
    assert!(env.contains(&"CARGO_TARGET_DIR=/run/koolade-runtime-qa/cargo-target".into()));
    assert!(env.contains(&"TMPDIR=/t".into()));
}

#[test]
fn locked_rust_verification_docs_and_clippy_keep_existing_tmpfs_layout() {
    let fixture = Fixture::new();
    let workspace = ValidatedWorkspace::inspect(&fixture.0).unwrap();
    for command in [
        "cargo +1.98.1 test --locked --doc",
        "cargo +1.98.1 clippy --locked --all-targets -- -D warnings",
    ] {
        let mut request = request_for_profile(
            ExecutionModeV1::Verification,
            RuntimeProfile::Rust,
            8 * 1024 * 1024 * 1024,
        );
        request.argv = vec!["sh".into(), "-s".into()];
        request.stdin = Some(command.into());
        let body = create_body(
            &request,
            &workspace,
            &identity(),
            &selected_image_profile(RuntimeProfile::Rust),
        )
        .unwrap();
        let tmpfs = body.host_config.unwrap().tmpfs.unwrap();
        assert!(!tmpfs.contains_key("/t"));
        assert_eq!(
            tmpfs_size(&tmpfs["/workspace"]),
            (131_072_u64 * 16 / 100) * 65_536
        );
        assert_eq!(
            tmpfs_size(&tmpfs["/run/koolade-runtime-qa"]),
            (131_072_u64 * 60 / 100) * 65_536
        );
        assert!(!body.env.unwrap().contains(&"TMPDIR=/t".into()));
    }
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
    assert!(!tmpfs.contains_key("/t"));
    assert!(!env.contains(&"TMPDIR=/t".into()));
}

#[test]
fn nextest_scratch_requires_exact_budget_and_shell_argv() {
    let fixture = Fixture::new();
    let workspace = ValidatedWorkspace::inspect(&fixture.0).unwrap();
    let mut request = request_for_profile(
        ExecutionModeV1::Verification,
        RuntimeProfile::Rust,
        4 * 1024 * 1024 * 1024,
    );
    request.argv = vec!["sh".into(), "-s".into()];
    request.stdin = Some("cargo +1.98.1 nextest run --locked --all-targets --no-fail-fast".into());
    let body = create_body(
        &request,
        &workspace,
        &identity(),
        &selected_image_profile(RuntimeProfile::Rust),
    )
    .unwrap();
    let tmpfs = body.host_config.unwrap().tmpfs.unwrap();
    assert!(!tmpfs.contains_key("/t"));
    assert!(tmpfs["/tmp"].contains("noexec"));
    assert!(tmpfs["/run"].contains("noexec"));
    assert!(!body.env.unwrap().contains(&"TMPDIR=/t".into()));

    let mut invalid_request = request_for_profile(
        ExecutionModeV1::Verification,
        RuntimeProfile::Rust,
        8 * 1024 * 1024 * 1024,
    );
    invalid_request.argv = vec!["/bin/sh".into(), "-s".into()];
    invalid_request.stdin =
        Some("cargo +1.98.1 nextest run --locked --all-targets --no-fail-fast".into());
    let error = match create_body(
        &invalid_request,
        &workspace,
        &identity(),
        &selected_image_profile(RuntimeProfile::Rust),
    ) {
        Err(error) => error,
        Ok(_) => panic!("absolute shell argv must be rejected by the production policy"),
    };
    assert_eq!(error.kind, ExecutionErrorKind::PolicyDenied);
}
