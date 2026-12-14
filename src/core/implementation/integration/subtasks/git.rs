use super::super::super::*;
use super::receipt::IntegratedSubtask;
use std::{collections::BTreeSet, path::Path};

#[cfg(test)]
pub(super) fn squash_reviewed_child(
    parent_repo: &Path,
    child_repo: &str,
    task_uid: &str,
    display_id: &str,
    reviewed_head: &str,
    runner: &Runner,
) -> anyhow::Result<()> {
    ensure_clean(parent_repo, runner)?;
    runner.git(
        parent_repo,
        &["fetch", "--no-tags", child_repo, reviewed_head],
    )?;
    anyhow::ensure!(
        runner.git(parent_repo, &["rev-parse", "FETCH_HEAD"])? == reviewed_head,
        "Fetched subtask head differs from its independently reviewed commit"
    );
    runner.git(parent_repo, &["merge", "--squash", "FETCH_HEAD"])?;
    runner.git(parent_repo, &["add", "-A"])?;
    let message = format!(
        "Integrate reviewed subtask {display_id}\n\nKoolade-Subtask-UID: {task_uid}\nKoolade-Subtask-Head: {reviewed_head}"
    );
    runner.git(parent_repo, &["commit", "-m", &message])?;
    ensure_clean(parent_repo, runner)
}

/// Create a squash commit using the dependent's validated private integration
/// head as Git's merge base. The tree is computed without changing the checkout.
pub(super) fn squash_reviewed_child_from_base(
    parent_repo: &Path,
    child_repo: &str,
    merge: &ReviewedMerge<'_>,
    runner: &Runner,
) -> anyhow::Result<String> {
    runner.git(
        parent_repo,
        &["fetch", "--no-tags", child_repo, merge.reviewed_head],
    )?;
    anyhow::ensure!(
        runner.git(parent_repo, &["rev-parse", "FETCH_HEAD"])? == merge.reviewed_head,
        "Fetched subtask head differs from its independently reviewed commit"
    );
    let tree = runner.git(
        parent_repo,
        &[
            "merge-tree",
            "--write-tree",
            &format!("--merge-base={}", merge.dependency_head),
            merge.current,
            "FETCH_HEAD",
        ],
    )?;
    anyhow::ensure!(
        crate::execution::contract::is_valid_sha(tree.trim()),
        "Reviewed subtask heads have an unresolved integration conflict"
    );
    let message = format!(
        "Integrate reviewed subtask {}\n\nKoolade-Subtask-UID: {}\nKoolade-Subtask-Head: {}",
        merge.display_id, merge.task_uid, merge.reviewed_head
    );
    Ok(runner
        .git(
            parent_repo,
            &[
                "commit-tree",
                tree.trim(),
                "-p",
                merge.current,
                "-m",
                &message,
            ],
        )?
        .trim()
        .to_owned())
}

pub(super) struct ReviewedMerge<'a> {
    pub(super) task_uid: &'a str,
    pub(super) display_id: &'a str,
    pub(super) reviewed_head: &'a str,
    pub(super) dependency_head: &'a str,
    pub(super) current: &'a str,
}

/// Validate one recovered squash commit against the deterministic merge that
/// should have produced it. This reads Git objects only; it does not move HEAD
/// or update the index/worktree.
pub(super) fn validate_recovered_commit(
    repo: &Path,
    commit: &str,
    merge: &ReviewedMerge<'_>,
    runner: &Runner,
) -> anyhow::Result<()> {
    let commit_line = runner.git(repo, &["rev-list", "--parents", "-n", "1", commit])?;
    let mut commit_fields = commit_line.split_whitespace();
    anyhow::ensure!(
        commit_fields.next() == Some(commit)
            && commit_fields.next() == Some(merge.current)
            && commit_fields.next().is_none(),
        "Recovered subtask commit has an unexpected parent or is a merge commit"
    );
    let actual_tree = runner.git(repo, &["rev-parse", &format!("{commit}^{{tree}}")])?;
    let expected_tree = runner.git(
        repo,
        &[
            "merge-tree",
            "--write-tree",
            &format!("--merge-base={}", merge.dependency_head),
            merge.current,
            merge.reviewed_head,
        ],
    )?;
    anyhow::ensure!(
        crate::execution::contract::is_valid_sha(expected_tree.trim())
            && actual_tree == expected_tree.trim(),
        "Recovered subtask commit tree differs from its deterministic reviewed integration"
    );
    let message = runner.git(repo, &["show", "-s", "--format=%B", commit])?;
    let uid_trailers = message
        .lines()
        .filter(|line| line.starts_with("Koolade-Subtask-UID:"))
        .collect::<Vec<_>>();
    let head_trailers = message
        .lines()
        .filter(|line| line.starts_with("Koolade-Subtask-Head:"))
        .collect::<Vec<_>>();
    let expected_uid = format!("Koolade-Subtask-UID: {}", merge.task_uid);
    let expected_head = format!("Koolade-Subtask-Head: {}", merge.reviewed_head);
    anyhow::ensure!(
        uid_trailers.len() == 1
            && uid_trailers[0] == expected_uid
            && head_trailers.len() == 1
            && head_trailers[0] == expected_head,
        "Recovered subtask commit markers differ from the expected task and reviewed head"
    );
    Ok(())
}

pub(super) fn integrated_children(
    parent_repo: &Path,
    base_sha: &str,
    end_ref: &str,
    expected: &[IntegratedSubtask],
    runner: &Runner,
) -> anyhow::Result<BTreeSet<String>> {
    anyhow::ensure!(
        runner
            .git(
                parent_repo,
                &["merge-base", "--is-ancestor", base_sha, end_ref]
            )
            .is_ok(),
        "Parent subtask integration is not based on its approved source commit"
    );
    let commits = runner.git(
        parent_repo,
        &["rev-list", "--reverse", &format!("{base_sha}..{end_ref}")],
    )?;
    let mut found = BTreeSet::new();
    for commit in commits.lines().filter(|commit| !commit.is_empty()) {
        let message = runner.git(parent_repo, &["show", "-s", "--format=%B", commit])?;
        let uid = message
            .lines()
            .find_map(|line| line.strip_prefix("Koolade-Subtask-UID: "));
        let head = message
            .lines()
            .find_map(|line| line.strip_prefix("Koolade-Subtask-Head: "));
        let (Some(uid), Some(head)) = (uid, head) else {
            anyhow::bail!(
                "Parent clone contains a commit outside deterministic subtask integration"
            );
        };
        anyhow::ensure!(
            expected
                .iter()
                .any(|child| child.task_uid == uid && child.reviewed_head_sha == head)
                && found.insert(uid.to_owned()),
            "Parent clone contains an unknown, stale, or duplicate subtask integration commit"
        );
    }
    Ok(found)
}

pub(super) fn validate_receipt_binding(
    repo: &Path,
    receipt_base: &str,
    approved_base: &str,
    integration_head: &str,
    verified_head: &str,
    expected: &[IntegratedSubtask],
    runner: &Runner,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        receipt_base == approved_base,
        "Subtask integration receipt is bound to a different approved base"
    );
    anyhow::ensure!(
        runner
            .git(
                repo,
                &[
                    "merge-base",
                    "--is-ancestor",
                    integration_head,
                    verified_head,
                ],
            )
            .is_ok(),
        "Verified parent head does not contain its recorded subtask integration"
    );
    let integrated = integrated_children(repo, receipt_base, integration_head, expected, runner)?;
    anyhow::ensure!(
        integrated.len() == expected.len(),
        "Recorded integration head does not contain every reviewed subtask commit"
    );
    Ok(())
}

pub(super) fn ensure_clean(repo: &Path, runner: &Runner) -> anyhow::Result<()> {
    anyhow::ensure!(
        runner
            .git(repo, &["status", "--porcelain", "--untracked-files=all"])?
            .trim()
            .is_empty(),
        "Task clone contains uncommitted changes; preserving it for review"
    );
    Ok(())
}
