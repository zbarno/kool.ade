use super::*;

#[cfg(target_os = "linux")]
#[test]
fn production_body_hook_attaches_fixed_private_passwd_only_for_staged_nextest() {
    use std::os::unix::fs::PermissionsExt;

    let fixture = Fixture::new();
    let workspace = ValidatedWorkspace::inspect(&fixture.0).unwrap();
    let mut request = rust_budget::request_for_profile(
        ExecutionModeV1::Verification,
        RuntimeProfile::Rust,
        8 * 1024 * 1024 * 1024,
    );
    request.argv = vec!["sh".into(), "-s".into()];
    request.stdin = Some("cargo +1.98.1 nextest run --locked --all-targets --no-fail-fast".into());
    let image = rust_budget::selected_image_profile(RuntimeProfile::Rust);
    let make_body = || {
        crate::execution::docker::sandbox::create_body_with_staged_quality_tools(
            &request,
            &workspace,
            &identity(),
            &image,
            None,
            None,
            true,
        )
        .unwrap()
    };
    let mut body = make_body();
    let passwd = crate::execution::docker::sandbox::local_passwd::LocalVerificationPasswd::attach_if_eligible(
        &mut body, &request, &image, true,
    ).unwrap().unwrap();
    let path = passwd.path().to_owned();
    assert_eq!(std::fs::read(&path).unwrap(), b"root:x:0:0:root:/root:/usr/sbin/nologin\nexecutor:x:10001:10001:executor:/home/executor:/usr/sbin/nologin\n");
    assert_eq!(
        std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o444
    );
    let directory = path.parent().unwrap().to_owned();
    assert_eq!(
        std::fs::metadata(&directory).unwrap().permissions().mode() & 0o777,
        0o700
    );
    let mounts = body.host_config.unwrap().mounts.unwrap();
    let mount = mounts
        .iter()
        .find(|mount| mount.target.as_deref() == Some("/etc/passwd"))
        .unwrap();
    assert_eq!(mount.source.as_deref(), path.to_str());
    assert_eq!(mount.read_only, Some(true));
    let bind = mount.bind_options.as_ref().unwrap();
    assert_eq!(
        bind.propagation,
        Some(bollard::models::MountBindOptionsPropagationEnum::RPRIVATE)
    );
    assert_eq!(bind.non_recursive, Some(true));
    assert_eq!(bind.create_mountpoint, Some(false));
    drop(passwd);
    assert!(!directory.exists());

    for (changed_request, staged) in [
        (request.clone(), false),
        (
            {
                let mut req = request.clone();
                req.stdin = Some("cargo +1.98.1 test --locked --doc".into());
                req
            },
            true,
        ),
        (
            {
                let mut req = request.clone();
                req.private_files_attached = true;
                req
            },
            true,
        ),
        (
            {
                let mut req = request.clone();
                req.argv = vec!["/bin/sh".into(), "-s".into()];
                req
            },
            true,
        ),
        (
            {
                let mut req = request.clone();
                req.stdin = Some("cargo +1.98.1 test --locked --doc".into());
                req
            },
            true,
        ),
    ] {
        let mut rejected_body = make_body();
        assert!(crate::execution::docker::sandbox::local_passwd::LocalVerificationPasswd::attach_if_eligible(
            &mut rejected_body, &changed_request, &image, staged,
        ).unwrap().is_none());
        assert!(
            rejected_body
                .host_config
                .unwrap()
                .mounts
                .unwrap()
                .iter()
                .all(|mount| mount.target.as_deref() != Some("/etc/passwd"))
        );
    }
}
