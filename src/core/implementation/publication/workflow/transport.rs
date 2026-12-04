use super::{HostedPullRequest, PlanningStore, Runner};

pub(super) struct Request<'a> {
    pub store: &'a PlanningStore,
    pub target: &'a HostedPullRequest<'a>,
    pub runner: &'a Runner,
    pub title: &'a str,
    pub body: &'a str,
    pub attempt_path: &'a str,
    pub expected_attempt: &'a [u8],
}

pub(super) fn publish(
    request: Request<'_>,
    ensure_branch: impl FnOnce() -> anyhow::Result<()>,
    verify: impl FnOnce() -> anyhow::Result<()>,
) -> anyhow::Result<(String, u64)> {
    let Request {
        store,
        target,
        runner,
        title,
        body,
        attempt_path,
        expected_attempt,
    } = request;
    let attempted = match store.read(attempt_path) {
        Ok(bytes) => {
            anyhow::ensure!(
                bytes == expected_attempt,
                "prior GitHub attempt belongs to different work"
            );
            true
        }
        Err(crate::artifacts::planning_store::StoreError::Io { source, .. })
            if source.kind() == std::io::ErrorKind::NotFound =>
        {
            false
        }
        Err(e) => return Err(e.into()),
    };
    let prs = target.existing(runner)?;
    let url = match prs.as_slice() {
        [pr] if attempted && pr["state"] == "OPEN" => pr["url"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("GitHub omitted the existing PR URL"))?
            .to_owned(),
        [] if !attempted => {
            ensure_branch()?;
            let body_dir = tempfile::tempdir()?;
            let path = body_dir.path().join("pr-body.md");
            std::fs::write(&path, body)?;
            verify()?;
            store.atomic_create(attempt_path, expected_attempt)?;
            target.create(title, &path, runner)?
        }
        [] => anyhow::bail!(
            "GitHub publication outcome is unknown; reconcile the recorded request before another create"
        ),
        _ => anyhow::bail!("assigned branch already has a different or closed pull request"),
    };
    let number = inspected_number(target, title, body, &url, runner)?;
    Ok((url, number))
}
fn inspected_number(
    target: &HostedPullRequest<'_>,
    title: &str,
    body: &str,
    url: &str,
    runner: &Runner,
) -> anyhow::Result<u64> {
    let prefix = format!("https://{}/pull/", target.repository);
    let number = url
        .strip_prefix(&prefix)
        .and_then(|n| n.parse::<u64>().ok())
        .filter(|n| *n > 0)
        .ok_or_else(|| anyhow::anyhow!("GitHub returned a PR from another repository"))?;
    let raw = runner.command(
        target.checkout,
        &runner.gh,
        &[
            "pr",
            "view",
            url,
            "--repo",
            target.repository,
            "--json",
            "url,state,number,headRefOid,baseRefOid,baseRefName,mergedAt,headRefName,isCrossRepository,title,body",
        ],
    )?;
    let record: serde_json::Value = serde_json::from_str(&raw)?;
    let inspection = target.inspect_record(url, &record)?;
    anyhow::ensure!(
        inspection.details.number == number
            && inspection.state == crate::core::implementation::PullRequestState::Open,
        "approved PR is not open"
    );
    anyhow::ensure!(
        record["url"] == url
            && record["headRefName"] == target.head_branch
            && record["isCrossRepository"] == false
            && record["title"] == title
            && record["body"] == body,
        "published branch, repository, title or body differs from the approved proposal"
    );
    Ok(number)
}

#[cfg(all(test, unix))]
mod tests;
