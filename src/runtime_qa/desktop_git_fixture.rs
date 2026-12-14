use super::{QaPlatform, QaRunRequestV1};

const PREFIX: &str = "git-bundle-v1:";
pub(crate) const EMPTY_OFFLINE_REFERENCE: &str = "git-empty-offline-v1";
pub(crate) const PRIVATE_CHECKOUT: &str = "/tmp/koolade-qa-fixture";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum DesktopGitFixture<'a> {
    Bundle(&'a str),
    EmptyOffline,
}

pub(crate) fn fixture(reference: Option<&str>) -> Result<Option<DesktopGitFixture<'_>>, String> {
    if reference == Some(EMPTY_OFFLINE_REFERENCE) {
        return Ok(Some(DesktopGitFixture::EmptyOffline));
    }
    Ok(bundle_path(reference)?.map(DesktopGitFixture::Bundle))
}

pub(crate) fn bind_empty_offline_request(
    previous: &QaRunRequestV1,
    run_id: String,
    session_id: String,
) -> Result<QaRunRequestV1, String> {
    if previous.relevant_platforms != [QaPlatform::LinuxDesktop]
        || previous.test_data_fixture_ref.is_some()
        || previous.workflow_subject.is_some()
        || run_id == session_id
        || run_id == previous.qa_run_id
        || run_id == previous.execution_session_id
        || session_id == previous.qa_run_id
        || session_id == previous.execution_session_id
    {
        return Err(
            "empty offline fixtures require a fresh no-fixture Linux Desktop request".into(),
        );
    }
    let mut request = previous.clone();
    request.qa_run_id = run_id;
    request.execution_session_id = session_id;
    request.test_data_fixture_ref = Some(EMPTY_OFFLINE_REFERENCE.into());
    request.validate()?;
    let mut comparable = request.clone();
    comparable.qa_run_id.clone_from(&previous.qa_run_id);
    comparable
        .execution_session_id
        .clone_from(&previous.execution_session_id);
    comparable
        .test_data_fixture_ref
        .clone_from(&previous.test_data_fixture_ref);
    if comparable != *previous {
        return Err("empty offline fixture request changed reviewed QA inputs".into());
    }
    Ok(request)
}

pub(crate) fn bundle_path(reference: Option<&str>) -> Result<Option<&str>, String> {
    let Some(path) = reference.and_then(|value| value.strip_prefix(PREFIX)) else {
        return Ok(None);
    };
    if path.len() > 512 - PREFIX.len()
        || !path.ends_with(".bundle")
        || path.contains(['\\', ':'])
        || path.chars().any(char::is_control)
        || path
            .split('/')
            .any(|part| matches!(part, "" | "." | ".." | ".git"))
    {
        return Err("Desktop QA Git fixture must name a workspace-relative .bundle file".into());
    }
    Ok(Some(path))
}

impl QaRunRequestV1 {
    pub(crate) fn desktop_git_bundle_path(&self) -> Result<Option<&str>, String> {
        let fixture = bundle_path(self.test_data_fixture_ref.as_deref())?;
        if fixture.is_some() && self.relevant_platforms != [QaPlatform::LinuxDesktop] {
            return Err("Git bundle fixtures require the isolated Linux Desktop QA driver".into());
        }
        Ok(fixture)
    }

    pub(crate) fn desktop_git_fixture(&self) -> Result<Option<DesktopGitFixture<'_>>, String> {
        let fixture = fixture(self.test_data_fixture_ref.as_deref())?;
        if fixture.is_some() && self.relevant_platforms != [QaPlatform::LinuxDesktop] {
            return Err("Git fixtures require the isolated Linux Desktop QA driver".into());
        }
        Ok(fixture)
    }

    pub(crate) fn verify_desktop_git_bundle_artifact(
        &self,
        paths: &[String],
    ) -> Result<(), String> {
        if let Some(bundle) = self.desktop_git_bundle_path()?
            && !paths.iter().any(|path| path == bundle)
        {
            return Err(
                "Desktop QA Git fixture is absent from the approved build artifacts".into(),
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn git_bundle_reference_accepts_only_canonical_workspace_paths() {
        assert_eq!(
            bundle_path(Some("git-bundle-v1:dist/synthetic.bundle")).unwrap(),
            Some("dist/synthetic.bundle")
        );
        assert_eq!(bundle_path(Some("original-fixture-id")).unwrap(), None);
        for reference in [
            "git-bundle-v1:",
            "git-bundle-v1:/fixture.bundle",
            "git-bundle-v1:dist/../fixture.bundle",
            "git-bundle-v1:dist//fixture.bundle",
            "git-bundle-v1:dist/.git/fixture.bundle",
            "git-bundle-v1:https://example.invalid/fixture.bundle",
            "git-bundle-v1:fixture.txt",
        ] {
            assert!(bundle_path(Some(reference)).is_err(), "{reference}");
        }
    }

    #[test]
    fn empty_offline_fixture_is_a_single_versioned_desktop_fixture_kind() {
        assert_eq!(
            fixture(Some(EMPTY_OFFLINE_REFERENCE)).unwrap(),
            Some(DesktopGitFixture::EmptyOffline)
        );
        assert_eq!(
            fixture(Some("git-empty-offline-v2")).unwrap(),
            None,
            "unknown fixture references retain the existing no-fixture meaning"
        );
        assert_eq!(
            fixture(Some("git-bundle-v1:dist/synthetic.bundle")).unwrap(),
            Some(DesktopGitFixture::Bundle("dist/synthetic.bundle"))
        );
    }
}
