use super::*;
use anyhow::ensure;
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WorkflowCheckObservation {
    pub(crate) publication: String,
    pub(crate) state: WorkflowCheckState,
    pub(crate) count: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum WorkflowCheckState {
    Unknown,
    Pending,
    Failed,
    ReportedPassing,
}

pub(crate) fn observe_workflow_checks(
    published: &PublishedWorkflowPr,
    publication: &str,
    checkout: &Path,
    cancel: Arc<AtomicBool>,
) -> anyhow::Result<WorkflowCheckObservation> {
    let (progress, _updates) = std::sync::mpsc::channel();
    let runner = Runner {
        gh: "gh".into(),
        runtime_config_source: None,
        deadline: std::time::Instant::now() + std::time::Duration::from_secs(20),
        cancel,
        progress,
        authorization_verifier: None,
    };
    ensure!(
        published
            .repository
            .strip_prefix("github.com/")
            .is_some_and(|path| {
                path.split_once('/').is_some_and(|(owner, name)| {
                    [owner, name].into_iter().all(|part| {
                        !part.is_empty()
                            && part.bytes().all(|byte| {
                                byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.')
                            })
                    })
                })
            })
            && published.number > 0
            && published.url
                == format!("https://{}/pull/{}", published.repository, published.number),
        "Saved pull request identity is invalid"
    );
    let output = runner.command(
        checkout,
        &runner.gh,
        &[
            "pr",
            "view",
            &published.number.to_string(),
            "--repo",
            &published.repository,
            "--json",
            "url,number,headRefOid,baseRefOid,isCrossRepository,statusCheckRollup",
        ],
    )?;
    inspect(&serde_json::from_str(&output)?, published, publication)
}

fn inspect(
    provider: &serde_json::Value,
    published: &PublishedWorkflowPr,
    publication: &str,
) -> anyhow::Result<WorkflowCheckObservation> {
    ensure!(
        provider["url"] == published.url
            && provider["number"] == published.number
            && provider["isCrossRepository"] == false
            && provider["headRefOid"] == published.head
            && provider["baseRefOid"] == published.base,
        "Pull request identity, head, or destination changed after publication"
    );
    let runs = provider["statusCheckRollup"]
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("GitHub omitted the pull request check summary"))?;
    ensure!(
        runs.len() <= 500,
        "Pull request check summary exceeds its limit"
    );
    use WorkflowCheckState::*;
    let mut state = Unknown;
    for run in runs {
        let next = match (
            run["__typename"].as_str(),
            run["status"].as_str(),
            run["conclusion"].as_str(),
            run["state"].as_str(),
        ) {
            (Some("CheckRun"), Some("COMPLETED"), Some("SUCCESS"), _)
            | (Some("StatusContext"), _, _, Some("SUCCESS")) => ReportedPassing,
            (Some("CheckRun"), Some("COMPLETED"), Some("SKIPPED" | "NEUTRAL"), _) => continue,
            (
                Some("CheckRun"),
                Some("COMPLETED"),
                Some(
                    "FAILURE" | "CANCELLED" | "TIMED_OUT" | "ACTION_REQUIRED" | "STALE"
                    | "STARTUP_FAILURE",
                ),
                _,
            )
            | (Some("StatusContext"), _, _, Some("FAILURE" | "ERROR")) => Failed,
            (
                Some("CheckRun"),
                Some("QUEUED" | "IN_PROGRESS" | "WAITING" | "REQUESTED" | "PENDING"),
                _,
                _,
            )
            | (Some("StatusContext"), _, _, Some("PENDING" | "EXPECTED")) => Pending,
            _ => {
                return Ok(WorkflowCheckObservation {
                    publication: publication.into(),
                    state: Unknown,
                    count: runs.len(),
                });
            }
        };
        state = match (state, next) {
            (Failed, _) | (_, Failed) => Failed,
            (Pending, _) | (_, Pending) => Pending,
            _ => ReportedPassing,
        };
    }
    Ok(WorkflowCheckObservation {
        publication: publication.into(),
        state,
        count: runs.len(),
    })
}

#[cfg(test)]
mod tests;
