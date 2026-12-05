use super::*;

pub(in crate::core::implementation) struct PullRequestInspection {
    pub(in crate::core::implementation) details: super::super::super::PullRequestDetails,
    pub(in crate::core::implementation) state: PullRequestState,
}

/// The provider response must match the exact immutable revisions approved for this PR.
pub(in crate::core::implementation) struct HostedPullRequest<'a> {
    pub checkout: &'a Path,
    pub repository: &'a str,
    pub head_branch: &'a str,
    pub base_branch: &'a str,
    pub head_sha: &'a str,
    pub base_sha: &'a str,
}

impl HostedPullRequest<'_> {
    pub(in crate::core::implementation) fn inspect(
        &self,
        url: &str,
        runner: &Runner,
    ) -> anyhow::Result<PullRequestInspection> {
        let response = runner.command(
            self.checkout,
            &runner.gh,
            &[
                "pr",
                "view",
                url,
                "--repo",
                self.repository,
                "--json",
                "url,state,number,headRefOid,baseRefOid,baseRefName,mergedAt",
            ],
        )?;
        let value: serde_json::Value = serde_json::from_str(&response)?;
        self.inspect_record(url, &value)
    }

    pub(in crate::core::implementation) fn inspect_record(
        &self,
        url: &str,
        value: &serde_json::Value,
    ) -> anyhow::Result<PullRequestInspection> {
        let provider_state = value["state"]
            .as_str()
            .and_then(PullRequestState::parse_api)
            .ok_or_else(|| anyhow::anyhow!("Provider omitted a valid pull request state"))?;
        anyhow::ensure!(
            matches!(
                provider_state,
                PullRequestState::Open | PullRequestState::Closed
            ),
            "Provider reports a merged pull request without an authoritative merge commit"
        );
        let details = pull_request_details(value, Some(url)).ok_or_else(|| {
            anyhow::anyhow!("Provider omitted required pull request head or base details")
        })?;
        anyhow::ensure!(
            details.head_sha == self.head_sha,
            "Provider pull request head differs from the reviewed implementation head; publication needs attention and review evidence must be refreshed"
        );
        anyhow::ensure!(
            details.base_branch == self.base_branch
                && details.base_sha.as_deref() == Some(self.base_sha),
            "Provider pull request base differs from the reviewed destination; refresh integration, review, QA, and specification evidence before publication"
        );
        Ok(PullRequestInspection {
            details,
            state: provider_state,
        })
    }

    pub(in crate::core::implementation) fn existing(
        &self,
        runner: &Runner,
    ) -> anyhow::Result<Vec<serde_json::Value>> {
        let output = runner.command(
            self.checkout,
            &runner.gh,
            &[
                "pr",
                "list",
                "--repo",
                self.repository,
                "--head",
                self.head_branch,
                "--base",
                self.base_branch,
                "--state",
                "all",
                "--json",
                "url,state,number,headRefOid,baseRefOid,baseRefName",
            ],
        )?;
        Ok(serde_json::from_str(&output)?)
    }

    pub(in crate::core::implementation) fn create(
        &self,
        title: &str,
        body: &Path,
        runner: &Runner,
    ) -> anyhow::Result<String> {
        runner.command(
            self.checkout,
            &runner.gh,
            &[
                "pr",
                "create",
                "--repo",
                self.repository,
                "--head",
                self.head_branch,
                "--base",
                self.base_branch,
                "--title",
                title,
                "--body-file",
                body.to_str()
                    .ok_or_else(|| anyhow::anyhow!("Invalid PR body path"))?,
            ],
        )
    }
}

fn pull_request_details(
    value: &serde_json::Value,
    url: Option<&str>,
) -> Option<super::super::super::PullRequestDetails> {
    let url = url?;
    let number = value["number"]
        .as_u64()
        .or_else(|| pull_request_number(url))?;
    let head_sha = value["headRefOid"].as_str()?;
    let base_sha = value["baseRefOid"]
        .as_str()
        .filter(|sha| valid_sha(sha))
        .map(str::to_owned);
    let base_branch = value["baseRefName"].as_str()?;
    (number > 0 && valid_sha(head_sha) && !base_branch.is_empty()).then(|| {
        super::super::super::PullRequestDetails {
            number,
            head_sha: head_sha.to_owned(),
            base_sha,
            base_branch: base_branch.to_owned(),
            merged_at: value["mergedAt"].as_str().map(str::to_owned),
        }
    })
}

fn pull_request_number(url: &str) -> Option<u64> {
    let (_, path) = url.strip_prefix("https://")?.split_once('/')?;
    let mut segments = path.trim_end_matches('/').rsplit('/');
    let number = segments.next()?.parse::<u64>().ok()?;
    (segments.next()? == "pull" && number > 0).then_some(number)
}

fn valid_sha(sha: &str) -> bool {
    matches!(sha.len(), 40 | 64) && sha.bytes().all(|byte| byte.is_ascii_hexdigit())
}
