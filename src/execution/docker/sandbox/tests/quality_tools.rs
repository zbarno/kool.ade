use super::*;
use crate::execution::docker::sandbox::create_body_with_staged_quality_tools;

#[test]
fn quality_tool_path_is_added_only_when_application_stages_tools() {
    let fixture = Fixture::new();
    let workspace = ValidatedWorkspace::inspect(&fixture.0).unwrap();
    let mut request = request(ExecutionModeV1::Implementation);
    let image = ImageLock::bundled()
        .unwrap()
        .select(RuntimeProfile::Rust, "amd64")
        .unwrap();
    request.image_digest = image.digest.clone();

    let default = create_body_with_staged_quality_tools(
        &request,
        &workspace,
        &identity(),
        &image,
        None,
        None,
        false,
    )
    .unwrap();
    assert!(
        !default
            .env
            .as_ref()
            .unwrap()
            .iter()
            .any(|value| value.starts_with("PATH=/run/koolade-runtime-qa/quality-tools:"))
    );

    let enabled = create_body_with_staged_quality_tools(
        &request,
        &workspace,
        &identity(),
        &image,
        None,
        None,
        true,
    )
    .unwrap();
    assert!(
        enabled
            .env
            .as_ref()
            .unwrap()
            .iter()
            .any(|value| value.starts_with("PATH=/run/koolade-runtime-qa/quality-tools:"))
    );
    assert_eq!(
        default.host_config.as_ref().unwrap().tmpfs,
        enabled.host_config.as_ref().unwrap().tmpfs
    );
    assert_eq!(
        default.host_config.as_ref().unwrap().mounts,
        enabled.host_config.as_ref().unwrap().mounts
    );
}
