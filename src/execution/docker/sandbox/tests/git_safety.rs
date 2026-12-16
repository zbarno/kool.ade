use super::*;

#[test]
fn git_trust_exception_is_scoped_to_the_assigned_workspace() {
    let fixture = Fixture::new();
    let workspace = ValidatedWorkspace::inspect(&fixture.0).unwrap();
    let body = create_body(
        &request(ExecutionModeV1::Implementation),
        &workspace,
        &identity(),
        &selected_image(),
    )
    .unwrap();

    let environment = body.env.unwrap();
    assert!(environment.contains(&"GIT_CONFIG_COUNT=1".into()));
    assert!(environment.contains(&"GIT_CONFIG_KEY_0=safe.directory".into()));
    assert!(environment.contains(&"GIT_CONFIG_VALUE_0=/workspace".into()));
}

/// Production request boundary: the actual `sh -s` request argv plus stdin
/// activates inspection policy, retaining the scoped safe.directory setting.
/// Exercises request validation and container environment construction; no
/// Docker or build is needed.
#[test]
fn implementation_inspection_request_keeps_scoped_git_environment() {
    let fixture = Fixture::new();
    let workspace = ValidatedWorkspace::inspect(&fixture.0).unwrap();
    let mut request = request(ExecutionModeV1::Implementation);
    request.argv = vec!["sh".into(), "-s".into()];
    request.stdin = Some("pwd; git status --short\n".into());
    let body = create_body(&request, &workspace, &identity(), &selected_image()).unwrap();

    let environment = body.env.unwrap();
    for expected in [
        "GIT_CONFIG_COUNT=1",
        "GIT_CONFIG_KEY_0=safe.directory",
        "GIT_CONFIG_VALUE_0=/workspace",
        "GIT_OPTIONAL_LOCKS=0",
        "GIT_CONFIG_NOSYSTEM=1",
        "GIT_CONFIG_GLOBAL=/dev/null",
        "GIT_NO_LAZY_FETCH=1",
    ] {
        assert!(
            environment.iter().any(|entry| entry == expected),
            "{expected}"
        );
    }
}
