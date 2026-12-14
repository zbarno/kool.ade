use super::super::*;
use super::{
    ChildState, git,
    receipt::{IntegratedSubtask, RECEIPT_FILE, read_receipt},
};
use crate::core::lifecycle::TaskRecord;
use std::{collections::BTreeSet, path::Path};

/// Select the receipt base only when every prerequisite is already in the
/// direct seed. With no overlap, replay the reviewed head from the approved
/// base so its cumulative prerequisite tree is retained. Partial overlap is
/// ambiguous and must stop before the assigned clone changes.
pub(super) fn select_dependency_merge_base(
    prerequisites: &[String],
    direct_dependencies: &BTreeSet<String>,
    approved_base: &str,
    validated_receipt_base: impl FnOnce() -> anyhow::Result<String>,
) -> anyhow::Result<String> {
    let overlap = prerequisites
        .iter()
        .filter(|uid| direct_dependencies.contains(*uid))
        .count();
    if overlap == 0 {
        return Ok(approved_base.to_owned());
    }
    anyhow::ensure!(
        overlap == prerequisites.len(),
        "Dependency receipt has only partial overlap with the direct seed"
    );
    validated_receipt_base()
}

pub(super) fn dependent_merge_base(
    state_root: &Path,
    child: &ChildState,
    children: &[ChildState],
    parent: &TaskRecord,
    parent_state: &Implementation,
    integrated: &BTreeSet<String>,
    runner: &Runner,
) -> anyhow::Result<String> {
    if child.task.dependency_task_uids.is_empty() {
        return Ok(parent_state.base_commit.clone());
    }
    let uid = &child.task.task_uid;
    let child_dir = super::super::super::state_paths::state_dir_by_task_uid(
        state_root,
        child.task.planning_item_uid.as_deref().unwrap_or(uid),
    )?
    .ok_or_else(|| anyhow::anyhow!("Verified subtask state directory is missing"))?;
    let receipt = read_receipt(&child_dir.join(RECEIPT_FILE))?.ok_or_else(|| {
        anyhow::anyhow!("Dependent subtask has no validated private integration receipt")
    })?;
    let mut expected = child
        .task
        .dependency_task_uids
        .iter()
        .map(|dependency_uid| {
            let dependency = children
                .iter()
                .find(|candidate| &candidate.task.task_uid == dependency_uid)
                .ok_or_else(|| anyhow::anyhow!("Subtask dependency is outside its parent"))?;
            Ok(IntegratedSubtask {
                task_uid: dependency_uid.clone(),
                reviewed_head_sha: dependency
                    .state
                    .verified_head
                    .clone()
                    .ok_or_else(|| anyhow::anyhow!("Dependency has no reviewed head"))?,
            })
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    expected.sort_by(|a, b| a.task_uid.cmp(&b.task_uid));
    let mut recorded = receipt.subtasks.clone();
    recorded.sort_by(|a, b| a.task_uid.cmp(&b.task_uid));
    anyhow::ensure!(
        receipt.parent_task_uid == parent.task_uid
            && receipt.base_sha == parent_state.base_commit
            && recorded == expected,
        "Dependent subtask receipt differs from reviewed siblings or approved base"
    );
    let reviewed_head = child
        .state
        .verified_head
        .as_deref()
        .expect("validated child head");
    git::validate_receipt_binding(
        &child.state.task_repository,
        &receipt.base_sha,
        &parent_state.base_commit,
        &receipt.integration_head_sha,
        reviewed_head,
        &receipt.subtasks,
        runner,
    )?;
    anyhow::ensure!(
        receipt
            .subtasks
            .iter()
            .all(|dependency| integrated.contains(&dependency.task_uid)),
        "Dependent subtask receipt includes a sibling not yet integrated into the parent"
    );
    Ok(receipt.integration_head_sha)
}
