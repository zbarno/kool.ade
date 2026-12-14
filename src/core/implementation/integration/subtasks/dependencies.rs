use super::super::super::*;
use super::{
    git::{ensure_clean, integrated_children, validate_receipt_binding},
    receipt::{IntegratedSubtask, RECEIPT_FILE, SubtaskIntegrationReceiptV1, read_receipt},
};
use crate::core::lifecycle::{LifecycleStore, TaskPhase};
use std::collections::BTreeSet;
use std::path::Path;
mod load;
mod recovery;
use load::load_reviewed_dependencies;

/// Seed an internal dependent subtask's clone with its reviewed same-parent
/// dependencies before the implementation harness is invoked.
pub(in crate::core::implementation) fn integrate_reviewed_dependencies(
    planning_store: &crate::artifacts::planning_store::PlanningStore,
    state_root: &Path,
    repo: &Path,
    dir: &Path,
    state: &mut Implementation,
    runner: &Runner,
) -> anyhow::Result<()> {
    let Some(planning_uid) = state.task_uid.as_deref() else {
        return Ok(());
    };
    let lifecycle = LifecycleStore::new(planning_store);
    let Some(task) = lifecycle.task_for_planning_item(planning_uid)? else {
        return Ok(());
    };
    let Some(parent_lifecycle_uid) = task.parent_task_uid.as_deref() else {
        return Ok(());
    };
    if task.dependency_task_uids.is_empty() {
        return Ok(());
    }
    anyhow::ensure!(
        state.task_repository_kind == TaskRepositoryKind::Clone && task.phase != TaskPhase::Done,
        "Reviewed dependencies require an unfinished subtask in its assigned clone"
    );
    let parent = lifecycle.load_task(parent_lifecycle_uid)?;
    anyhow::ensure!(
        parent.parent_task_uid.is_none(),
        "Only a standalone lifecycle task can own dependent subtasks"
    );
    let parent_planning_uid = parent
        .planning_item_uid
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!("Subtask parent has no planning identity"))?;
    let dependencies = load_reviewed_dependencies(
        planning_store,
        state_root,
        &task,
        &parent,
        parent_planning_uid,
        state,
        runner,
    )?;
    verification::prepare_task_workspace(repo, dir, state, runner)?;
    let planned = dependencies
        .iter()
        .map(|(dependency, saved)| IntegratedSubtask {
            task_uid: dependency.task_uid.clone(),
            reviewed_head_sha: saved.verified_head.clone().expect("validated head"),
        })
        .collect::<Vec<_>>();
    let receipt_path = dir.join(RECEIPT_FILE);
    let existing = read_receipt(&receipt_path)?;
    if let Some(receipt) = existing {
        anyhow::ensure!(
            receipt.parent_task_uid == parent_lifecycle_uid
                && receipt.base_sha == state.base_commit
                && receipt.subtasks == planned,
            "Saved dependency integration receipt differs from the approved sibling heads; preserve the clone for review"
        );
        let current_head = runner.git(&state.task_repository, &["rev-parse", "HEAD"])?;
        anyhow::ensure!(
            runner.git(&state.task_repository, &["symbolic-ref", "--short", "HEAD"])?
                == state.branch,
            "Assigned clone is no longer on its recorded implementation branch"
        );
        if let Some(verified_head) = state.verified_head.as_deref() {
            anyhow::ensure!(
                runner
                    .git(
                        &state.task_repository,
                        &[
                            "merge-base",
                            "--is-ancestor",
                            &receipt.integration_head_sha,
                            verified_head,
                        ],
                    )
                    .is_ok(),
                "Verified implementation head does not contain its recorded dependency integration"
            );
        }
        validate_receipt_binding(
            &state.task_repository,
            &receipt.base_sha,
            &state.base_commit,
            &receipt.integration_head_sha,
            &current_head,
            &planned,
            runner,
        )?;
        anyhow::ensure!(
            runner.git(&state.task_repository, &["rev-parse", "HEAD"])? == current_head,
            "Assigned clone HEAD changed while validating its dependency receipt"
        );
        return Ok(());
    }
    anyhow::ensure!(
        state.verified_head.is_none(),
        "Implementation was verified before dependency integration; preserve the clone for review"
    );
    ensure_clean(&state.task_repository, runner)?;
    let graph = dependencies
        .iter()
        .map(|(task, _)| (task.task_uid.clone(), task.dependency_task_uids.clone()))
        .collect::<Vec<_>>();
    let order = dependency_order(&graph)?;
    let original_head = runner.git(&state.task_repository, &["rev-parse", "HEAD"])?;
    let mut integrated = recovery::validate_prefix(
        state_root,
        &original_head,
        &dependencies,
        &order,
        &parent,
        state,
        runner,
    )?;
    let children = dependencies
        .iter()
        .map(|(task, child_state)| super::load::ChildState {
            task: task.clone(),
            state: child_state.clone(),
        })
        .collect::<Vec<_>>();
    let direct_uids = planned
        .iter()
        .map(|item| item.task_uid.clone())
        .collect::<BTreeSet<_>>();
    let mut integration_head = original_head.clone();
    for index in order {
        let (dependency, saved) = &dependencies[index];
        if integrated.contains(&dependency.task_uid) {
            continue;
        }
        let merge_base = super::validation::select_dependency_merge_base(
            &dependency.dependency_task_uids,
            &direct_uids,
            &state.base_commit,
            || {
                super::validation::dependent_merge_base(
                    state_root,
                    &children[index],
                    &children,
                    &parent,
                    state,
                    &integrated,
                    runner,
                )
            },
        )?;
        let child_repo = saved
            .task_repository
            .to_str()
            .ok_or_else(|| anyhow::anyhow!("Dependency clone path is not UTF-8"))?;
        integration_head = super::git::squash_reviewed_child_from_base(
            &state.task_repository,
            child_repo,
            &super::git::ReviewedMerge {
                task_uid: &dependency.task_uid,
                display_id: dependency
                    .planning_item_uid
                    .as_deref()
                    .unwrap_or(&dependency.task_uid),
                reviewed_head: saved.verified_head.as_deref().expect("validated head"),
                dependency_head: &merge_base,
                current: &integration_head,
            },
            runner,
        )?;
        integrated.insert(dependency.task_uid.clone());
    }
    ensure_clean(&state.task_repository, runner)?;
    anyhow::ensure!(
        runner.git(&state.task_repository, &["rev-parse", "HEAD"])? == original_head,
        "Assigned clone HEAD changed while dependency integration was prepared"
    );
    if integration_head != original_head {
        anyhow::ensure!(
            runner.git(&state.task_repository, &["symbolic-ref", "--short", "HEAD"])?
                == state.branch,
            "Assigned clone branch changed while dependency integration was prepared"
        );
        runner.git(
            &state.task_repository,
            &[
                "merge",
                "--ff-only",
                "--no-overwrite-ignore",
                &integration_head,
            ],
        )?;
    }
    anyhow::ensure!(
        runner.git(&state.task_repository, &["rev-parse", "HEAD"])? == integration_head,
        "Assigned clone HEAD changed before the dependency integration receipt was saved"
    );
    let integrated = integrated_children(
        &state.task_repository,
        &state.base_commit,
        &integration_head,
        &planned,
        runner,
    )?;
    anyhow::ensure!(
        integrated.len() == planned.len(),
        "New dependency integration does not contain every planned reviewed sibling"
    );
    let receipt = SubtaskIntegrationReceiptV1 {
        schema_version: 1,
        parent_task_uid: parent_lifecycle_uid.to_owned(),
        base_sha: state.base_commit.clone(),
        integration_head_sha: integration_head,
        subtasks: planned,
    };
    receipt.validate()?;
    crate::artifacts::atomic_write_bytes(&receipt_path, &serde_json::to_vec_pretty(&receipt)?)?;
    runner.update(format!(
        "Integrated {} reviewed sibling dependencies into the assigned clone before implementation…",
        receipt.subtasks.len()
    ));
    Ok(())
}

pub(super) fn dependency_order(
    dependencies: &[(String, Vec<String>)],
) -> anyhow::Result<Vec<usize>> {
    let mut pending = (0..dependencies.len()).collect::<Vec<_>>();
    let mut ordered = Vec::with_capacity(pending.len());
    let mut done = BTreeSet::new();
    while !pending.is_empty() {
        let ready = pending
            .iter()
            .position(|index| {
                dependencies[*index]
                    .1
                    .iter()
                    .filter(|uid| dependencies.iter().any(|(task_uid, _)| task_uid == *uid))
                    .all(|uid| done.contains(uid))
            })
            .ok_or_else(|| {
                anyhow::anyhow!("Reviewed dependency graph has no topological integration order")
            })?;
        let index = pending.remove(ready);
        done.insert(dependencies[index].0.clone());
        ordered.push(index);
    }
    Ok(ordered)
}
