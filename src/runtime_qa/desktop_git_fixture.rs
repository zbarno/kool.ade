use super::{QaPlatform, QaRunRequestV1};

const PREFIX: &str = "git-bundle-v1:";
pub(crate) const PRIVATE_CHECKOUT: &str = "/tmp/koolade-qa-fixture";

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
}
