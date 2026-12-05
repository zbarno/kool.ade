//! Collect the commits, changed files and complete diff used by the native PR Preparer.
use super::super::Runner;
use std::{
    fs,
    path::{Path, PathBuf},
};

const MAX_DIFF_BYTES: u64 = 48 * 1024;
#[derive(PartialEq, Eq)]
pub(crate) struct GitChanges {
    pub commits: Vec<String>,
    pub files: Vec<String>,
    pub diff: String,
}

pub(in crate::core::implementation) fn collect(
    repository: &Path,
    dir: &Path,
    base: &str,
    head: &str,
    runner: &Runner,
) -> anyhow::Result<GitChanges> {
    let commits = runner
        .git(
            repository,
            &["rev-list", "--reverse", &format!("{base}..{head}")],
        )?
        .lines()
        .map(str::to_owned)
        .collect::<Vec<_>>();
    anyhow::ensure!(!commits.is_empty(), "PR scope has no commits");
    let paths_file = dir.join("pr-preparer-paths.tmp");
    let paths = capture_git(
        runner,
        repository,
        &[
            "diff",
            "--name-only",
            "-z",
            &format!("{base}...{head}"),
            "--",
        ],
        &paths_file,
        None,
    )?;
    let files = paths
        .split(|byte| *byte == 0)
        .filter(|path| !path.is_empty())
        .map(|path| {
            String::from_utf8(path.to_vec())
                .map_err(|_| anyhow::anyhow!("PR file path is not valid UTF-8"))
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    anyhow::ensure!(!files.is_empty(), "PR scope has no changed files");
    let diff = capture_git(
        runner,
        repository,
        &[
            "diff",
            "--no-ext-diff",
            "--no-color",
            &format!("{base}...{head}"),
            "--",
        ],
        &dir.join("pr-preparer-diff.tmp"),
        Some(MAX_DIFF_BYTES),
    )?;
    let diff = String::from_utf8(diff)
        .map_err(|_| anyhow::anyhow!("PR Preparer requires a UTF-8 integrated diff"))?;
    Ok(GitChanges {
        commits,
        files,
        diff,
    })
}

fn capture_git(
    runner: &Runner,
    repo: &Path,
    args: &[&str],
    path: &Path,
    max_bytes: Option<u64>,
) -> anyhow::Result<Vec<u8>> {
    let _cleanup = TemporaryCapture(path.to_owned());
    if let Some(limit) = max_bytes {
        runner.git_to_file_bounded(repo, args, path, limit)?;
    } else {
        runner.git_to_file(repo, args, path)?;
    }
    Ok(fs::read(path)?)
}

struct TemporaryCapture(PathBuf);

impl Drop for TemporaryCapture {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

#[cfg(target_os = "linux")]
pub(crate) struct WorkflowPublicationDestination {
    pub sha: String,
    pub repository_identity: String,
    pub hosted_repository: Option<String>,
}

#[cfg(target_os = "linux")]
pub(crate) fn workflow_publication_changes(
    repository: &Path,
    store: &crate::artifacts::planning_store::PlanningStore,
    code: &Path,
    intent: &crate::core::git_intent::GitIntentV1,
    head: &str,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> anyhow::Result<(WorkflowPublicationDestination, GitChanges)> {
    let scratch = tempfile::tempdir()?;
    let source = crate::core::project_repos::ProjectManifest::load(store)?.target(
        store,
        code,
        &intent.repository_id,
    )?;
    let runner = Runner {
        gh: "gh".into(),
        runtime_config_source: Some(source.clone()),
        deadline: std::time::Instant::now() + crate::core::turn::configured_turn_timeout(),
        cancel,
        progress: std::sync::mpsc::channel().0,
        authorization_verifier: None,
    };
    runner.git(
        repository,
        &["merge-base", "--is-ancestor", &intent.source_sha, head],
    )?;
    let reviewed = collect(
        repository,
        scratch.path(),
        &intent.source_sha,
        head,
        &runner,
    )?;
    let cache = super::super::repository_cache::RepositoryCache::open(
        &source,
        store,
        &intent.repository_id,
        &runner,
    )?;
    let destination = cache
        .destination_head(&intent.destination_ref, &runner)?
        .ok_or_else(|| anyhow::anyhow!("selected publication destination is unavailable"))?;
    if destination != intent.source_sha {
        // The destination may contain unrelated work. Import its objects only into
        // a controller-owned scratch repository, separate from the PR Preparer checkout.
        let comparison = tempfile::tempdir()?;
        let comparison = comparison.path();
        runner.git(comparison, &["init", "-q"])?;
        let reviewed_repository = repository
            .to_str()
            .ok_or_else(|| anyhow::anyhow!("invalid reviewed repository path"))?;
        runner.git(
            comparison,
            &[
                "fetch",
                "--no-tags",
                "--no-write-fetch-head",
                reviewed_repository,
                head,
            ],
        )?;
        let objects = if cache.fetch_url.is_some() {
            &cache.path
        } else {
            &source
        };
        let path = objects
            .to_str()
            .ok_or_else(|| anyhow::anyhow!("invalid repository path"))?;
        runner.git(
            comparison,
            &[
                "fetch",
                "--no-tags",
                "--no-write-fetch-head",
                path,
                &destination,
            ],
        )?;
        let proposed = collect(comparison, scratch.path(), &destination, head, &runner)?;
        anyhow::ensure!(
            proposed == reviewed,
            "the destination branch changes the reviewed commits, files or diff; refresh integration and review before publication"
        );
    }
    let hosted_repository = hosted_repository(&cache)?;
    Ok((
        WorkflowPublicationDestination {
            sha: destination,
            repository_identity: cache.identity,
            hosted_repository,
        },
        reviewed,
    ))
}

#[cfg(target_os = "linux")]
pub(super) fn hosted_repository(
    cache: &super::super::repository_cache::RepositoryCache,
) -> anyhow::Result<Option<String>> {
    Ok(match cache.origin_url.as_deref() {
        None => None,
        Some(origin) => {
            let push = cache.push_identity_url.as_deref().unwrap_or(origin);
            let effective = cache.push_url.as_deref().unwrap_or(origin);
            let name = super::validate_target_remotes(origin, push, effective)?;
            let fetch = cache.fetch_url.as_deref().unwrap_or(origin);
            super::validate_target_remotes(origin, fetch, effective)?;
            // Local Git transports can verify a preview but have no hosted PR identity.
            let network_origin = origin.starts_with("https://")
                || origin.starts_with("ssh://")
                || origin.starts_with("git@");
            if network_origin {
                let mut parts = name.split('/');
                let valid = (0..3).all(|_| {
                    parts.next().is_some_and(|part| {
                        !matches!(part, "" | "." | "..")
                            && part
                                .bytes()
                                .all(|byte| byte.is_ascii_alphanumeric() || b"-._".contains(&byte))
                    })
                }) && parts.next().is_none();
                anyhow::ensure!(valid, "invalid hosted repository identity");
                Some(name)
            } else {
                None
            }
        }
    })
}
