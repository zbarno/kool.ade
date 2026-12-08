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
