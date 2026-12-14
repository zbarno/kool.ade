use super::super::*;
use super::git::ensure_clean;
use crate::core::lifecycle::{LifecycleStore, TaskPhase, TaskRecord};
use std::{collections::BTreeSet, path::Path};

pub(super) struct ChildState {
    pub(super) task: TaskRecord,
    pub(super) state: Implementation,
}

pub(super) fn load_children(
    state_root: &Path,
    planning_store: &crate::artifacts::planning_store::PlanningStore,
    parent: &TaskRecord,
    parent_state: &Implementation,
    runner: &Runner,
) -> anyhow::Result<Vec<ChildState>> {
    let lifecycle = LifecycleStore::new(planning_store);
    let mut children = parent
        .subtask_uids
        .iter()
        .map(|uid| lifecycle.load_task(uid))
        .collect::<Result<Vec<_>, _>>()?;
    anyhow::ensure!(
        children.len() == parent.subtask_uids.len()
            && children.iter().all(|child| {
                child.parent_task_uid.as_deref() == Some(parent.task_uid.as_str())
                    && child.feature_uid == parent.feature_uid
                    && child.phase == TaskPhase::Done
                    && child.code_review.as_ref().is_some_and(|receipt| {
                        receipt.decision == crate::core::lifecycle::GateDecision::Approved
                    })
                    && child.runtime_qa.as_ref().is_some_and(|receipt| {
                        receipt.decision == crate::core::lifecycle::GateDecision::Approved
                    })
                    && child.spec_reconciliation.is_some()
            }),
        "Parent task cannot start until every owned subtask has current review, QA, and specification receipts"
    );
    let mut ordered = Vec::with_capacity(children.len());
    while !children.is_empty() {
        let completed = ordered
            .iter()
            .map(|child: &TaskRecord| child.task_uid.as_str())
            .collect::<BTreeSet<_>>();
        let ready = children.iter().position(|child| {
            child
                .dependency_task_uids
                .iter()
                .filter(|dependency| parent.subtask_uids.contains(dependency))
                .all(|dependency| completed.contains(dependency.as_str()))
        });
        let Some(index) = ready else {
            anyhow::bail!("Validated subtask graph has no topological integration order");
        };
        ordered.push(children.remove(index));
    }
    ordered
        .into_iter()
        .map(|task| {
            let planning_uid = task
                .planning_item_uid
                .as_deref()
                .ok_or_else(|| anyhow::anyhow!("Subtask has no planning item identity"))?;
            let state_dir =
                super::super::state_paths::state_dir_by_task_uid(state_root, planning_uid)?
                    .ok_or_else(|| {
                        anyhow::anyhow!("Verified subtask implementation state is missing")
                    })?;
            let state = read_state_file(&state_dir.join("state.json"))?;
            anyhow::ensure!(
                state.task_uid.as_deref() == Some(planning_uid)
                    && state.status == ImplementationStatus::AwaitingApproval
                    && state.pr_url.is_none()
                    && state.pr_state.is_none()
                    && state.merged_commit.is_none()
                    && state.verified_head.as_deref() == task.reviewed_code_head_sha.as_deref()
                    && state.repository_id == parent_state.repository_id,
                "Subtask implementation state is not locally verified for this parent repository"
            );
            anyhow::ensure!(
                task_repository::validate_clone_path_at(&state, &state.task_repository).is_ok(),
                "Subtask clone path is outside its Kool.ad/e allocation"
            );
            anyhow::ensure!(
                state.task_repository_kind == TaskRepositoryKind::Clone
                    && state.base_commit == parent_state.base_commit
                    && state.source_branch == parent_state.source_branch
                    && state.base == parent_state.base
                    && state.repository_identity == parent_state.repository_identity
                    && state.repository_cache == parent_state.repository_cache,
                "Subtask and parent clones do not share the approved repository baseline"
            );
            let head = state.verified_head.as_deref().unwrap_or_default();
            anyhow::ensure!(
                runner.git(&state.task_repository, &["rev-parse", "HEAD"])? == head
                    && runner.git(&state.task_repository, &["symbolic-ref", "--short", "HEAD"])?
                        == state.branch
                    && runner
                        .git(
                            &state.task_repository,
                            &["merge-base", "--is-ancestor", &state.base_commit, head]
                        )
                        .is_ok(),
                "Subtask clone no longer matches its reviewed head and base"
            );
            ensure_clean(&state.task_repository, runner)?;
            Ok(ChildState { task, state })
        })
        .collect()
}
