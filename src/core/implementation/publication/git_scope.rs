//! Collect the commits, changed files and complete diff used by the native PR Preparer.
use super::super::Runner;
use std::{
    fs,
    path::{Path, PathBuf},
};

const MAX_DIFF_BYTES: u64 = 48 * 1024;
pub(in crate::core::implementation) struct GitChanges {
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
pub(crate) fn workflow_publication_changes(
    repository: &Path,
    base: &str,
    head: &str,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> anyhow::Result<(Vec<String>, Vec<String>, String)> {
    let scratch = tempfile::tempdir()?;
    let runner = Runner {
        gh: "gh".into(),
        runtime_config_source: None,
        deadline: std::time::Instant::now() + crate::core::turn::configured_turn_timeout(),
        cancel,
        progress: std::sync::mpsc::channel().0,
        authorization_verifier: None,
    };
    runner.git(repository, &["merge-base", "--is-ancestor", base, head])?;
    let changes = collect(repository, scratch.path(), base, head, &runner)?;
    Ok((changes.commits, changes.files, changes.diff))
}
