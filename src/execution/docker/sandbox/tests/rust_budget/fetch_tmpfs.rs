use super::*;
use crate::execution::errors::ExecutionErrorKind;

#[test]
fn exact_rust_implementation_fetch_redistributes_existing_tmpfs_capacity() {
    let fixture = Fixture::new();
    let workspace = ValidatedWorkspace::inspect(&fixture.0).unwrap();
    let mut request = request_for_profile(
        ExecutionModeV1::Implementation,
        RuntimeProfile::Rust,
        4 * 1024 * 1024 * 1024,
    );
    request.argv = vec!["sh".into(), "-s".into()];
    request.stdin = Some("cargo fetch --locked --offline".into());
    let body = create_body(
        &request,
        &workspace,
        &identity(),
        &selected_image_profile(RuntimeProfile::Rust),
    )
    .unwrap();
    let tmpfs = body.host_config.unwrap().tmpfs.unwrap();
    let targets = [
        "/workspace",
        "/tmp",
        "/run",
        "/home/executor",
        "/run/koolade-runtime-qa",
    ];
    let sizes = targets.map(|target| tmpfs_size(&tmpfs[target]));
    let total = request.resource_budget.temporary_disk_bytes;
    let expected = fetch_mount_sizes(total);
    assert_eq!(sizes, expected);
    assert!(sizes.iter().all(|size| size % 65_536 == 0));
    assert_eq!(sizes.iter().sum::<u64>(), total - 3 * 65_536);
    assert!(sizes[3] >= 981_000_000);
    assert!(tmpfs["/workspace"].contains("rw,exec,nosuid,nodev"));
    for target in ["/tmp", "/run", "/home/executor"] {
        assert!(tmpfs[target].contains("rw,nosuid,nodev,noexec"));
    }
    assert!(tmpfs["/run/koolade-runtime-qa"].contains("rw,nosuid,nodev,exec,size="));
    let env = body.env.unwrap();
    assert!(env.iter().all(|entry| {
        !entry.starts_with("CARGO_TARGET_DIR=")
            && !entry.starts_with("CARGO_BUILD_JOBS=")
            && !entry.starts_with("CARGO_PROFILE_")
            && !entry.starts_with("CARGO_INCREMENTAL=")
    }));
}

#[test]
fn fetch_tmpfs_capacity_requires_the_exact_ordinary_implementation_request() {
    let fixture = Fixture::new();
    let workspace = ValidatedWorkspace::inspect(&fixture.0).unwrap();
    let rust = selected_image_profile(RuntimeProfile::Rust);
    let mut request = broker_cargo_request("cargo fetch --locked --offline", &["sh", "-s"]);
    assert_fetch_budget(&request, &workspace, &rust, true);

    request.stdin = Some("cargo fetch --locked".into());
    assert_fetch_budget(&request, &workspace, &rust, false);
    request.stdin = Some("cargo fetch --locked --offline && true".into());
    assert_fetch_budget(&request, &workspace, &rust, false);
    request.stdin = Some("cargo fetch --locked --offline".into());
    request.argv = vec!["/bin/sh".into(), "-s".into()];
    assert_policy_denied(&request, &workspace, &rust);

    request.argv = vec!["sh".into(), "-s".into()];
    request.private_files_attached = true;
    assert_fetch_budget(&request, &workspace, &rust, false);

    request.private_files_attached = false;
    for mode in [
        ExecutionModeV1::Verification,
        ExecutionModeV1::PlanningReadOnly,
    ] {
        let mut other_mode = request.clone();
        other_mode.mode = mode;
        other_mode.policy =
            ExecutionPolicyV1::for_mode(mode, other_mode.resource_budget.clone(), BTreeSet::new())
                .unwrap()
                .without_scoped_workspace_write();
        assert_fetch_budget(&other_mode, &workspace, &rust, false);
    }
    let mut general_request = request_for_profile(
        ExecutionModeV1::Implementation,
        RuntimeProfile::General,
        16 * 1024 * 1024,
    );
    general_request.argv = vec!["sh".into(), "-s".into()];
    general_request.stdin = Some("cargo fetch --locked --offline".into());
    assert_fetch_budget(
        &general_request,
        &workspace,
        &selected_image_profile(RuntimeProfile::General),
        false,
    );
}

fn assert_fetch_budget(
    request: &ExecutionRequestV1,
    workspace: &ValidatedWorkspace,
    image: &SelectedImage,
    redistributed: bool,
) {
    let body = create_body(request, workspace, &identity(), image).unwrap();
    let tmpfs = body.host_config.unwrap().tmpfs.unwrap();
    for target in [
        "/workspace",
        "/tmp",
        "/run",
        "/home/executor",
        "/run/koolade-runtime-qa",
    ] {
        let expected = if redistributed {
            fetch_mount_sizes(request.resource_budget.temporary_disk_bytes)[mount_index(target)]
        } else {
            request.resource_budget.temporary_disk_bytes / 5
        };
        assert_eq!(tmpfs_size(&tmpfs[target]), expected);
    }
}

fn assert_policy_denied(
    request: &ExecutionRequestV1,
    workspace: &ValidatedWorkspace,
    image: &SelectedImage,
) {
    let error = create_body(request, workspace, &identity(), image).unwrap_err();
    assert_eq!(error.kind, ExecutionErrorKind::PolicyDenied);
}

fn fetch_mount_sizes(budget: u64) -> [u64; 5] {
    let pages = budget / 65_536;
    [25, 5, 5, 60, 5].map(|percent| pages * percent / 100 * 65_536)
}

fn mount_index(target: &str) -> usize {
    match target {
        "/workspace" => 0,
        "/tmp" => 1,
        "/run" => 2,
        "/home/executor" => 3,
        "/run/koolade-runtime-qa" => 4,
        _ => unreachable!(),
    }
}
