use super::super::super::super::*;
use super::ensure_clean;
use crate::core::lifecycle::{GateDecision, LifecycleStore, TaskPhase, TaskRecord};
use std::path::Path;

pub(super) fn load_reviewed_dependencies(
    planning_store: &crate::artifacts::planning_store::PlanningStore,
    state_root: &Path,
    task: &TaskRecord,
    parent: &TaskRecord,
    parent_planning_uid: &str,
    state: &Implementation,
    runner: &Runner,
) -> anyhow::Result<Vec<(TaskRecord, Implementation)>> {
    let lifecycle = LifecycleStore::new(planning_store);
    let own = lifecycle.load_task(&task.task_uid)?;
    anyhow::ensure!(
        &own == task,
        "Subtask lifecycle identity changed while resolving dependencies"
    );
    let current_parent = lifecycle.load_task(&parent.task_uid)?;
    anyhow::ensure!(
        &current_parent == parent,
        "Subtask parent identity changed while resolving dependencies"
    );
    let own_planning_uid = own
        .planning_item_uid
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!("Subtask has no planning identity"))?;
    let workflow = crate::artifacts::task_docs::load_workflow(planning_store)?;
    let documents = crate::artifacts::task_docs::load_board(planning_store, &workflow);
    let own_doc = documents
        .iter()
        .find(|doc| {
            doc.identity
                .as_ref()
                .is_some_and(|id| id.uid == own_planning_uid)
        })
        .ok_or_else(|| {
            anyhow::anyhow!("Subtask planning identity is not on the approved task board")
        })?;
    let own_metadata = own_doc
        .metadata
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("Subtask has no task metadata"))?;
    anyhow::ensure!(
        own_doc.metadata_error.is_none()
            && state.task_uid.as_deref() == Some(own_planning_uid)
            && parent.feature_uid == task.feature_uid
            && parent.planning_item_uid.as_deref() == Some(parent_planning_uid)
            && own.planning_item_uid.as_deref() == Some(own_metadata.uid.as_str())
            && own_metadata.parent_task_uid.as_deref() == Some(parent_planning_uid)
            && task.parent_task_uid.as_deref() == Some(parent.task_uid.as_str())
            && parent.subtask_uids.contains(&task.task_uid),
        "Subtask lifecycle and planning identities disagree"
    );
    anyhow::ensure!(
        own_doc.path == state.ticket && own_doc.text == state.ticket_text,
        "Subtask story changed since implementation started"
    );
    let mut result = Vec::with_capacity(task.dependency_task_uids.len());
    for uid in &task.dependency_task_uids {
        let dependency = lifecycle.load_task(uid)?;
        anyhow::ensure!(
            dependency.parent_task_uid.as_deref() == Some(parent.task_uid.as_str())
                && dependency.feature_uid == task.feature_uid
                && dependency.phase == TaskPhase::Done
                && dependency
                    .code_review
                    .as_ref()
                    .is_some_and(|receipt| receipt.decision == GateDecision::Approved)
                && dependency
                    .runtime_qa
                    .as_ref()
                    .is_some_and(|receipt| receipt.decision == GateDecision::Approved)
                && dependency
                    .spec_reconciliation
                    .as_ref()
                    .is_some_and(|receipt| receipt.decision == GateDecision::Approved)
                && dependency.reviewed_code_head_sha.is_some(),
            "Dependency is not a reviewed, QA-approved, reconciled sibling subtask"
        );
        let dependency_planning_uid = dependency
            .planning_item_uid
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("Dependency has no planning identity"))?;
        let doc = documents
            .iter()
            .find(|doc| {
                doc.identity
                    .as_ref()
                    .is_some_and(|identity| identity.uid == dependency_planning_uid)
            })
            .ok_or_else(|| {
                anyhow::anyhow!("Dependency planning identity is not on the approved task board")
            })?;
        let metadata = doc
            .metadata
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("Dependency has no task metadata"))?;
        anyhow::ensure!(
            doc.metadata_error.is_none()
                && metadata.uid == dependency_planning_uid
                && metadata.uid != own_metadata.uid
                && metadata.batch_uid == own_metadata.batch_uid
                && metadata.parent_task_uid.as_deref() == Some(parent_planning_uid)
                && own_metadata.dependency_uids.contains(&metadata.uid)
                && dependency.parent_task_uid.as_deref() == Some(parent.task_uid.as_str())
                && parent.subtask_uids.contains(&dependency.task_uid),
            "Dependency planning identity does not match the same parent and approved batch"
        );
        let saved_dir = super::super::super::super::state_paths::state_dir_by_task_uid(
            state_root,
            dependency_planning_uid,
        )?
        .ok_or_else(|| anyhow::anyhow!("Verified dependency implementation state is missing"))?;
        let saved = read_state_file(&saved_dir.join("state.json"))?;
        anyhow::ensure!(
            saved.task_uid.as_deref() == Some(dependency_planning_uid)
                && saved.ticket == doc.path
                && saved.ticket_text == doc.text
                && saved.status == ImplementationStatus::AwaitingApproval
                && saved.pr_url.is_none()
                && saved.pr_state.is_none()
                && saved.merged_commit.is_none()
                && dependency
                    .reviewed_code_head_sha
                    .as_deref()
                    .is_some_and(|head| { saved.verified_head.as_deref() == Some(head) })
                && state.repository_id.is_some()
                && saved.repository_id == state.repository_id
                && saved.task_repository_kind == TaskRepositoryKind::Clone
                && saved.base_commit == state.base_commit
                && saved.source_branch == state.source_branch
                && saved.base == state.base
                && state.repository_identity.is_some()
                && saved.repository_identity == state.repository_identity
                && state.repository_cache.is_some()
                && saved.repository_cache == state.repository_cache,
            "Dependency state differs from its reviewed story, head, repository, or approved base"
        );
        task_repository::validate_clone_path_at(&saved, &saved.task_repository)?;
        let head = saved.verified_head.as_deref().expect("validated head");
        anyhow::ensure!(
            runner.git(&saved.task_repository, &["rev-parse", "HEAD"])? == head
                && runner.git(&saved.task_repository, &["symbolic-ref", "--short", "HEAD"])?
                    == saved.branch
                && runner
                    .git(
                        &saved.task_repository,
                        &["merge-base", "--is-ancestor", &saved.base_commit, head]
                    )
                    .is_ok(),
            "Dependency clone no longer matches its reviewed head and approved base"
        );
        ensure_clean(&saved.task_repository, runner)?;
        result.push((dependency, saved));
    }
    Ok(result)
}
