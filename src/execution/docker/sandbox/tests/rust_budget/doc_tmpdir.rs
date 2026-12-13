use super::*;
use bollard::models::ContainerCreateBody;

fn verification_body(command: &str) -> ContainerCreateBody {
    let fixture = Fixture::new();
    let workspace = ValidatedWorkspace::inspect(&fixture.0).unwrap();
    let mut request = request_for_profile(
        ExecutionModeV1::Verification,
        RuntimeProfile::Rust,
        8 * 1024 * 1024 * 1024,
    );
    request.argv = vec!["sh".into(), "-s".into()];
    request.stdin = Some(command.into());
    create_body(
        &request,
        &workspace,
        &identity(),
        &selected_image_profile(RuntimeProfile::Rust),
    )
    .unwrap()
}

#[test]
fn locked_rust_doc_verification_uses_executor_tmpfs_for_rustdoc() {
    let body = verification_body("cargo +1.98.1 test --locked --doc");
    let tmpfs = body.host_config.unwrap().tmpfs.unwrap();
    let env = body.env.unwrap();

    assert!(tmpfs["/tmp"].contains("rw,nosuid,nodev,noexec"));
    assert!(tmpfs["/run/koolade-runtime-qa"].contains("rw,nosuid,nodev,exec"));
    assert!(!tmpfs.contains_key("/t"));
    assert!(env.contains(&"TMPDIR=/run/koolade-runtime-qa".into()));
}

#[test]
fn wrapped_doc_command_is_recognized_but_other_commands_keep_default_tmpdir() {
    let wrapped = verification_body(
        "export KOOLADE_TASK_REPOSITORY=/workspace; /bin/sh -c 'cargo +1.98.1 test --locked --doc'",
    );
    assert!(
        wrapped
            .env
            .unwrap()
            .contains(&"TMPDIR=/run/koolade-runtime-qa".into())
    );

    let other = verification_body("cargo +1.98.1 test --locked --all-targets");
    let tmpfs = other.host_config.unwrap().tmpfs.unwrap();
    let env = other.env.unwrap();
    assert!(tmpfs["/tmp"].contains("rw,nosuid,nodev,noexec"));
    assert!(!env.iter().any(|entry| entry.starts_with("TMPDIR=")));
}
