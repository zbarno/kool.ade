use super::super::*;
use crate::core::lifecycle::LifecycleStore;
use std::{collections::BTreeSet, path::Path};
mod dependencies;
mod git;
mod load;
mod pull_request;
mod receipt;
#[cfg(test)]
#[path = "subtasks/tests.rs"]
mod tests;
mod validation;
pub(in crate::core::implementation) use dependencies::integrate_reviewed_dependencies;
use git::{ReviewedMerge, ensure_clean};
pub(super) use pull_request::validate_for_pr;
use receipt::{IntegratedSubtask, RECEIPT_FILE, SubtaskIntegrationReceiptV1, read_receipt};

use load::{ChildState, load_children};

/// Integrate every verified subtask into the controlled parent clone before
/// the parent implementer, reviewer, QA worker, and spec reconciler run.
pub fn integrate_subtasks(
    planning_store: &crate::artifacts::planning_store::PlanningStore,
    state_root: &Path,
    repo: &Path,
    dir: &Path,
    parent_state: &mut Implementation,
    runner: &Runner,
) -> anyhow::Result<()> {
    let Some(planning_uid) = parent_state.task_uid.as_deref() else {
        return Ok(());
    };
    let lifecycle = LifecycleStore::new(planning_store);
    let Some(parent) = lifecycle.task_for_planning_item(planning_uid)? else {
        return Ok(());
    };
    if parent.subtask_uids.is_empty() {
        return Ok(());
    }
    anyhow::ensure!(
        parent.parent_task_uid.is_none(),
        "Only a standalone lifecycle task can integrate subtasks"
    );
    anyhow::ensure!(
        parent_state.task_repository_kind == TaskRepositoryKind::Clone,
        "Subtasks require a controlled parent clone"
    );
    let children = load_children(state_root, planning_store, &parent, parent_state, runner)?;
    verification::prepare_task_workspace(repo, dir, parent_state, runner)?;
    let planned = children
        .iter()
        .map(|child| IntegratedSubtask {
            task_uid: child.task.task_uid.clone(),
            reviewed_head_sha: child
                .state
                .verified_head
                .clone()
                .expect("child validation requires a verified head"),
        })
        .collect::<Vec<_>>();
    let path = dir.join(RECEIPT_FILE);
    let existing = read_receipt(&path)?;
    if let Some(receipt) = existing.as_ref() {
        anyhow::ensure!(
            receipt.parent_task_uid == parent.task_uid
                && receipt.base_sha == parent_state.base_commit
                && receipt.subtasks == planned,
            "Saved subtask integration receipt differs from the approved child heads; preserve the parent clone for review"
        );
        anyhow::ensure!(
            runner
                .git(
                    &parent_state.task_repository,
                    &[
                        "merge-base",
                        "--is-ancestor",
                        &receipt.integration_head_sha,
                        "HEAD",
                    ],
                )
                .is_ok(),
            "Saved subtask integration is not present in the parent clone"
        );
        if let Some(verified_head) = parent_state.verified_head.as_deref() {
            anyhow::ensure!(
                runner
                    .git(
                        &parent_state.task_repository,
                        &[
                            "merge-base",
                            "--is-ancestor",
                            &receipt.integration_head_sha,
                            verified_head
                        ],
                    )
                    .is_ok(),
                "Parent verification head does not contain its recorded subtask integration"
            );
        }
        return Ok(());
    }
    anyhow::ensure!(
        parent_state.verified_head.is_none(),
        "Parent task was verified before required subtask integration; preserve it for review"
    );
    ensure_clean(&parent_state.task_repository, runner)?;
    let original_head = runner.git(&parent_state.task_repository, &["rev-parse", "HEAD"])?;
    anyhow::ensure!(
        runner
            .git(
                &parent_state.task_repository,
                &[
                    "merge-base",
                    "--is-ancestor",
                    &parent_state.base_commit,
                    &original_head,
                ],
            )
            .is_ok(),
        "Parent subtask integration is not based on its approved source commit"
    );
    let recovered = runner.git(
        &parent_state.task_repository,
        &[
            "rev-list",
            "--first-parent",
            "--reverse",
            &format!("{}..{original_head}", parent_state.base_commit),
        ],
    )?;
    let recovered = recovered
        .lines()
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>();
    anyhow::ensure!(
        recovered.len() <= children.len(),
        "Parent clone contains commits beyond the deterministic subtask integration prefix"
    );
    anyhow::ensure!(
        recovered
            .last()
            .copied()
            .unwrap_or(parent_state.base_commit.as_str())
            == original_head.as_str(),
        "Pinned parent HEAD does not match the recovered subtask prefix"
    );
    let mut integrated = BTreeSet::new();
    let mut recovered_parent = parent_state.base_commit.clone();
    for (child, commit) in children.iter().zip(recovered) {
        let uid = &child.task.task_uid;
        let head = child
            .state
            .verified_head
            .as_deref()
            .expect("validated head");
        let merge_base = validation::dependent_merge_base(
            state_root,
            child,
            &children,
            &parent,
            parent_state,
            &integrated,
            runner,
        )?;
        let child_repo = child
            .state
            .task_repository
            .to_str()
            .ok_or_else(|| anyhow::anyhow!("Subtask repository path is not UTF-8"))?;
        runner.git(
            &parent_state.task_repository,
            &["fetch", "--no-tags", child_repo, head],
        )?;
        anyhow::ensure!(
            runner.git(&parent_state.task_repository, &["rev-parse", "FETCH_HEAD"])? == head,
            "Fetched subtask head differs from its independently reviewed commit"
        );
        git::validate_recovered_commit(
            &parent_state.task_repository,
            commit,
            &ReviewedMerge {
                task_uid: uid,
                display_id: child.task.planning_item_uid.as_deref().unwrap_or(uid),
                reviewed_head: head,
                dependency_head: &merge_base,
                current: &recovered_parent,
            },
            runner,
        )?;
        recovered_parent = commit.to_string();
        integrated.insert(uid.clone());
    }

    let mut integration_head = original_head.clone();
    for child in &children {
        let uid = &child.task.task_uid;
        let head = child
            .state
            .verified_head
            .as_deref()
            .expect("child validation requires a verified head");
        if integrated.contains(uid) {
            continue;
        }
        let child_repo = child
            .state
            .task_repository
            .to_str()
            .ok_or_else(|| anyhow::anyhow!("Subtask repository path is not UTF-8"))?;
        let merge_base = validation::dependent_merge_base(
            state_root,
            child,
            &children,
            &parent,
            parent_state,
            &integrated,
            runner,
        )?;
        integration_head = git::squash_reviewed_child_from_base(
            &parent_state.task_repository,
            child_repo,
            &ReviewedMerge {
                task_uid: uid,
                display_id: child.task.planning_item_uid.as_deref().unwrap_or(uid),
                reviewed_head: head,
                dependency_head: &merge_base,
                current: &integration_head,
            },
            runner,
        )?;
        integrated.insert(uid.clone());
    }

    ensure_clean(&parent_state.task_repository, runner)?;
    anyhow::ensure!(
        runner.git(
            &parent_state.task_repository,
            &["symbolic-ref", "--short", "HEAD"]
        )? == parent_state.branch,
        "Parent clone is no longer on its assigned branch; preserving it for review"
    );
    anyhow::ensure!(
        runner.git(&parent_state.task_repository, &["rev-parse", "HEAD"])? == original_head,
        "Parent clone HEAD changed while subtask merges were being prepared; preserving it for review"
    );
    if integration_head != original_head {
        runner.git(
            &parent_state.task_repository,
            &[
                "merge",
                "--ff-only",
                "--no-overwrite-ignore",
                &integration_head,
            ],
        )?;
    }
    anyhow::ensure!(
        runner.git(&parent_state.task_repository, &["rev-parse", "HEAD"])? == integration_head,
        "Parent clone HEAD changed before the subtask integration receipt was saved"
    );

    let receipt = SubtaskIntegrationReceiptV1 {
        schema_version: 1,
        parent_task_uid: parent.task_uid,
        base_sha: parent_state.base_commit.clone(),
        integration_head_sha: integration_head,
        subtasks: planned,
    };
    receipt.validate()?;
    crate::artifacts::atomic_write_bytes(&path, &serde_json::to_vec_pretty(&receipt)?)?;
    runner.update(format!(
        "Integrated {} independently reviewed subtasks into the parent clone before final verification…",
        receipt.subtasks.len()
    ));
    Ok(())
}
