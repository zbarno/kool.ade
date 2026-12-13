#[cfg(not(test))]
use super::github::{github_repository, github_repository_from_remote};
use super::github::{remote_branch_sha_optional, trusted_origin_url};
use crate::core::published_specs::PublishedSpecPin;
use sha2::{Digest, Sha256};
use std::path::Path;

/// A lost private receipt must not let renewal create a second PR while an
/// earlier consent's deterministic remote branch still exists.
pub(crate) fn ensure_no_prior_publication_branch(
    repository_root: &Path,
    pin: &PublishedSpecPin,
    consent_digest: &str,
) -> anyhow::Result<()> {
    let remote = trusted_origin_url(repository_root)?;
    #[cfg(not(test))]
    let repository = {
        let expected = github_repository_from_remote(&remote)?.ok_or_else(|| {
            anyhow::anyhow!("origin must identify the GitHub repository used for publication")
        })?;
        let actual = github_repository(repository_root, std::ffi::OsStr::new("gh"))?;
        anyhow::ensure!(
            actual == expected,
            "GitHub CLI repository does not match the origin publication remote"
        );
        actual
    };
    #[cfg(test)]
    let _ = remote;
    check_publication(pin, consent_digest, |_branch, branch_ref| {
        let branch_exists = remote_branch_sha_optional(repository_root, branch_ref)?.is_some();
        #[cfg(not(test))]
        let pull_request_exists = prior_pull_request_exists(repository_root, &repository, _branch)?;
        #[cfg(test)]
        let pull_request_exists = false;
        Ok(RemotePublicationEvidence {
            branch_exists,
            pull_request_exists,
        })
    })
}

#[derive(Default)]
struct RemotePublicationEvidence {
    branch_exists: bool,
    pull_request_exists: bool,
}

fn check_publication(
    pin: &PublishedSpecPin,
    consent_digest: &str,
    inspect_remote: impl FnOnce(&str, &str) -> anyhow::Result<RemotePublicationEvidence>,
) -> anyhow::Result<()> {
    let branch = branch_name(pin, consent_digest);
    let branch_ref = format!("refs/heads/{branch}");
    let evidence = inspect_remote(&branch, &branch_ref)?;
    if evidence.branch_exists || evidence.pull_request_exists {
        anyhow::bail!(
            "An earlier publication branch or pull request ({branch}) exists without a saved receipt. Recover or resolve that publication before renewing consent."
        );
    }
    Ok(())
}

fn branch_name(pin: &PublishedSpecPin, consent_digest: &str) -> String {
    let mut digest = Sha256::new();
    digest.update(pin.commit_sha.as_bytes());
    digest.update(consent_digest.as_bytes());
    let branch_id = format!("{:x}", digest.finalize());
    format!("docs/koolade-spec-{}", &branch_id[..16])
}

#[cfg(not(test))]
fn prior_pull_request_exists(
    repository_root: &Path,
    repository: &str,
    branch: &str,
) -> anyhow::Result<bool> {
    let output = super::git::gh_output(
        std::ffi::OsStr::new("gh"),
        repository_root,
        &[
            "pr",
            "list",
            "--head",
            branch,
            "--state",
            "all",
            "--limit",
            "2",
            "--repo",
            repository,
            "--json",
            "headRefName,headRepository",
        ],
    )?;
    let prs: Vec<serde_json::Value> = serde_json::from_str(&output)?;
    anyhow::ensure!(
        prs.len() <= 1,
        "multiple pull requests match the prior publication branch"
    );
    Ok(!prs.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synthetic_remote_prior_branch_blocks_duplicate_renewal() {
        let pin = PublishedSpecPin {
            repository_id: "synthetic-repository".into(),
            reference: "refs/heads/main".into(),
            commit_sha: "a".repeat(40),
        };
        let digest = "b".repeat(64);
        let branch = branch_name(&pin, &digest);
        let mut remote_refs = std::collections::BTreeMap::new();
        remote_refs.insert(format!("refs/heads/{branch}"), true);
        assert!(
            check_publication(&pin, &digest, |requested_branch, reference| {
                assert_eq!(requested_branch, branch);
                Ok(RemotePublicationEvidence {
                    branch_exists: remote_refs.get(reference).copied().unwrap_or(false),
                    pull_request_exists: false,
                })
            })
            .is_err()
        );
        remote_refs.clear();
        assert!(
            check_publication(&pin, &digest, |_, reference| {
                Ok(RemotePublicationEvidence {
                    branch_exists: remote_refs.get(reference).copied().unwrap_or(false),
                    pull_request_exists: true,
                })
            })
            .is_err()
        );
        assert!(
            check_publication(&pin, &digest, |_, reference| {
                Ok(RemotePublicationEvidence {
                    branch_exists: remote_refs.get(reference).copied().unwrap_or(false),
                    pull_request_exists: false,
                })
            })
            .is_ok()
        );
    }
}
