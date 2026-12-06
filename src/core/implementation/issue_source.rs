//! Read a GitHub issue within the selected repository. Provider text is source data.
use super::{Runner, checks};
use crate::harness::prompt_catalog::{EvidenceConfidentiality, EvidenceItem, EvidenceOrigin};
use anyhow::{Context, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    path::Path,
    sync::{Arc, atomic::AtomicBool, mpsc},
    time::{Duration, Instant},
};

const MAX_BODY_BYTES: usize = 16 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitHubIssueSource {
    pub(crate) repository: String,
    pub(crate) issue: GitHubIssue,
    pub(crate) source_digest: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct GitHubIssue {
    pub(crate) id: String,
    pub(crate) number: u64,
    pub(crate) url: String,
    pub(crate) title: String,
    pub(crate) body: String,
    pub(crate) updated_at: String,
}

pub(crate) fn read_github_issue(
    checkout: &Path,
    reference: &str,
    cancel: Arc<AtomicBool>,
) -> anyhow::Result<GitHubIssueSource> {
    let (progress, _updates) = mpsc::channel();
    let runner = Runner {
        gh: "gh".into(),
        runtime_config_source: None,
        deadline: Instant::now() + Duration::from_secs(20),
        cancel,
        progress,
        authorization_verifier: None,
    };
    let repository = repository_for_runner(&runner, checkout)?;
    let number = issue_number(reference, &repository)?;
    let response = runner
        .command(
            checkout,
            &runner.gh,
            &[
                "issue",
                "view",
                &number.to_string(),
                "--repo",
                &repository,
                "--json",
                "id,number,url,title,body,updatedAt",
            ],
        )
        .map_err(|_| {
            anyhow::anyhow!("Could not read the issue from the selected GitHub repository")
        })?;
    parse_issue(&response, &repository, number)
}

pub(crate) fn checkout_repository(checkout: &Path) -> anyhow::Result<String> {
    let (progress, _updates) = mpsc::channel();
    let runner = Runner {
        gh: "gh".into(),
        runtime_config_source: None,
        deadline: Instant::now() + Duration::from_secs(2),
        cancel: Arc::new(AtomicBool::new(false)),
        progress,
        authorization_verifier: None,
    };
    repository_for_runner(&runner, checkout)
}

fn repository_for_runner(runner: &Runner, checkout: &Path) -> anyhow::Result<String> {
    let remote = runner.git(
        checkout,
        &["config", "--local", "--get", "remote.origin.url"],
    )?;
    let repository = checks::for_remote(&remote)
        .and_then(|provider| provider.repository(&remote))
        .context("The selected checkout needs a GitHub origin")?;
    ensure!(
        repository.split('/').skip(1).all(|part| {
            part != "."
                && part != ".."
                && part
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))
        }),
        "The selected checkout has an invalid GitHub repository name"
    );
    Ok(repository)
}

fn issue_number(reference: &str, repository: &str) -> anyhow::Result<u64> {
    let reference = reference.trim();
    let prefix = format!("https://{repository}/issues/");
    let number = reference
        .get(..prefix.len())
        .filter(|candidate| candidate.eq_ignore_ascii_case(&prefix))
        .and_then(|_| reference.get(prefix.len()..))
        .unwrap_or(reference);
    ensure!(
        !number.is_empty() && number.bytes().all(|c| c.is_ascii_digit()),
        "Enter an issue number or an issue URL for the selected repository"
    );
    number
        .parse::<u64>()
        .ok()
        .filter(|n| *n > 0)
        .context("The GitHub issue number is invalid")
}

fn parse_issue(response: &str, repository: &str, number: u64) -> anyhow::Result<GitHubIssueSource> {
    let issue: GitHubIssue =
        serde_json::from_str(response).context("GitHub returned invalid issue data")?;
    ensure!(
        issue.number == number
            && issue
                .url
                .eq_ignore_ascii_case(&format!("https://{repository}/issues/{number}")),
        "GitHub returned an issue outside the requested repository or number"
    );
    ensure!(
        !issue.id.is_empty()
            && issue.id.len() <= 128
            && !issue.title.trim().is_empty()
            && issue.title.len() <= 1024
            && issue.body.len() <= MAX_BODY_BYTES
            && !issue.title.chars().any(char::is_control)
            && !issue
                .body
                .chars()
                .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t')),
        "The issue contains unsupported or oversized text"
    );
    chrono::DateTime::parse_from_rfc3339(&issue.updated_at)
        .context("GitHub omitted a valid issue revision time")?;
    let bytes = serde_json::to_vec(&issue)?;
    Ok(GitHubIssueSource {
        repository: repository.into(),
        issue,
        source_digest: format!("{:x}", Sha256::digest(bytes)),
    })
}

impl GitHubIssueSource {
    pub(crate) fn evidence(&self, workspace: &str) -> anyhow::Result<Vec<EvidenceItem>> {
        let raw = serde_json::to_string(&self.issue)?;
        let verified = parse_issue(&raw, &self.repository, self.issue.number)?;
        ensure!(
            self.source_digest == verified.source_digest,
            "The stored issue snapshot does not match its source digest"
        );
        let mut remaining = raw.as_str();
        let mut items = Vec::new();
        while !remaining.is_empty() {
            let boundary = remaining.floor_char_boundary(remaining.len().min(16 * 1024));
            let (content, rest) = remaining.split_at(boundary);
            items.push(EvidenceItem {
                id: format!("github-issue-{}", items.len() + 1),
                workspace_uid: workspace.to_owned(),
                origin: EvidenceOrigin::Tool,
                confidentiality: EvidenceConfidentiality::WorkspacePrivate,
                source: format!("{} (sha256 {})", self.issue.url, self.source_digest),
                content: content.to_owned(),
            });
            remaining = rest;
        }
        Ok(items)
    }
}

#[cfg(test)]
mod tests;
