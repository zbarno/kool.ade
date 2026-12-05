//! Resolve the selected destination immediately before execution authorization.
use super::*;

impl RepositoryCache {
    pub(in crate::core::implementation) fn destination_head(
        &self,
        branch: &str,
        runner: &Runner,
    ) -> anyhow::Result<Option<String>> {
        self.validate_branch(branch, runner)?;
        let Some(remote) = self.fetch_url.as_deref() else {
            let Some(checkout) = runner.runtime_config_source.as_deref() else {
                return Ok(None);
            };
            // A local repository has no advertisement. Bind its ref to the
            // same canonical checkout and endpoints used to allocate the cache.
            if self.origin_url.is_some()
                || self.identity
                    != identity_for_repository(
                        "",
                        effective_remote_url(checkout, false, runner)?.as_deref(),
                        effective_remote_url(checkout, true, runner)?.as_deref(),
                        checkout,
                    )?
            {
                return Ok(None);
            }
            let head = runner.git(
                checkout,
                &[
                    "rev-parse",
                    "--verify",
                    &format!("refs/heads/{branch}^{{commit}}"),
                ],
            )?;
            return Ok(Some(head));
        };
        let remote_ref = format!("refs/heads/{branch}");
        let advertised = runner.git(&self.path, &["ls-remote", "--heads", remote, &remote_ref])?;
        if advertised.is_empty() {
            return Ok(None);
        }
        self.refresh_branch(branch, runner).map(Some)
    }
}
