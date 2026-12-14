use super::*;
use crate::artifacts::planning_store::PlanningStore;

/// Collect objective history evidence for explicit commit references in a
/// ticket before a worker starts. Exact-footprint requirements often name an
/// older checkpoint; this makes the changes already present at the task base
/// visible and reviewable before implementation or recovery begins.
pub fn completed_dependency_context(
    planning_root: &Path,
    ticket: &str,
    ticket_text: &str,
) -> anyhow::Result<Option<String>> {
    let store = PlanningStore::new(
        uuid::Uuid::nil(),
        planning_root,
        crate::artifacts::planning_store::StoreMode::ManagedLocal,
    );
    completed_dependency_context_with_store(&store, planning_root, ticket, ticket_text)
}

pub fn completed_dependency_context_with_store(
    planning_store: &PlanningStore,
    state_root: &Path,
    ticket: &str,
    ticket_text: &str,
) -> anyhow::Result<Option<String>> {
    let (current_text, _, metadata) = read_ticket_and_identity(planning_store, ticket)?;
    anyhow::ensure!(
        current_text == ticket_text,
        "Task changed while resolving dependencies"
    );
    let dependencies = if let Some(metadata) = metadata.as_ref() {
        let workflow = crate::artifacts::task_docs::load_workflow(planning_store)?;
        let documents = crate::artifacts::task_docs::load_board(planning_store, &workflow);
        metadata
            .dependency_uids
            .iter()
            .map(|uid| {
                let dependency = documents
                    .iter()
                    .find(|doc| doc.identity.as_ref().is_some_and(|id| &id.uid == uid))
                    .ok_or_else(|| {
                        anyhow::anyhow!("Dependency identity {uid} is not on the task board")
                    })?;
                let dependency_metadata = dependency.metadata.as_ref().ok_or_else(|| {
                    anyhow::anyhow!(
                        "Dependency {} lacks Kool.ad/e task metadata",
                        dependency.path
                    )
                })?;
                anyhow::ensure!(
                    dependency_metadata.batch_uid == metadata.batch_uid,
                    "Task dependency must be in the same batch"
                );
                anyhow::ensure!(
                    dependency.metadata_error.is_none(),
                    "Dependency {} has invalid task metadata",
                    dependency.path
                );
                Ok((
                    dependency.path.clone(),
                    Some(uid.clone()),
                    dependency_metadata.clone(),
                ))
            })
            .collect::<anyhow::Result<Vec<_>>>()?
    } else {
        anyhow::bail!("Task {ticket} lacks current Kool.ad/e task metadata")
    };
    let mut context = String::new();
    let lifecycle = crate::core::lifecycle::LifecycleStore::new(planning_store);
    let current_task = match metadata.as_ref() {
        Some(metadata) => lifecycle.task_for_planning_item(&metadata.uid)?,
        None => None,
    };
    for (relative, expected_uid, dependency_metadata) in dependencies {
        anyhow::ensure!(relative.as_str() != ticket, "Task cannot depend on itself");
        let record = load(state_root, &relative)
            .ok_or_else(|| anyhow::anyhow!("Dependency {relative} has no implementation record"))?;
        if let Some(expected_uid) = expected_uid.as_deref() {
            anyhow::ensure!(
                record.task_uid.as_deref() == Some(expected_uid),
                "Dependency {relative} implementation state belongs to another task identity"
            );
        }
        let story_path = planning_store
            .planning_layout()
            .canonical_path(&relative)
            .ok_or_else(|| anyhow::anyhow!("Invalid dependency task path"))?;
        let story = crate::artifacts::task_docs::visible_content(&String::from_utf8(
            planning_store.read_planning_path(&story_path)?,
        )?);
        anyhow::ensure!(
            story == record.ticket_text,
            "Dependency {relative} story changed"
        );
        let reviewed_sibling = if let (Some(current), Some(expected_uid), Some(current_metadata)) = (
            current_task.as_ref(),
            expected_uid.as_deref(),
            metadata.as_ref(),
        ) {
            let dependency = lifecycle.task_for_planning_item(expected_uid)?;
            let parent = current
                .parent_task_uid
                .as_deref()
                .map(|parent_uid| lifecycle.load_task(parent_uid))
                .transpose()?;
            dependency.as_ref().is_some_and(|dependency| {
                parent.as_ref().is_some_and(|parent| {
                    reviewed_sibling_binding(
                        current,
                        dependency,
                        parent,
                        current_metadata,
                        &dependency_metadata,
                        &record,
                    )
                })
            })
        } else {
            false
        };
        anyhow::ensure!(
            reviewed_sibling
                || ((record.status == ImplementationStatus::Completed
                    || record.pr_state == Some(PullRequestState::Merged))
                    && record.merged_commit.is_some()),
            "Dependency {relative} has not merged or passed same-parent reviewed-subtask gates"
        );
        let (commit_label, commit) = match record.merged_commit.as_deref() {
            Some(commit) => ("Merged commit", commit),
            None => ("Verified commit", record.verified_head.as_deref().unwrap()),
        };
        context.push_str(&format!(
            "\n=== Verified dependency {relative} ===\n{commit_label}: {commit}\n{}\n",
            story.chars().take(6_000).collect::<String>()
        ));
    }
    Ok((!context.is_empty()).then_some(context))
}

pub(in crate::core::implementation) fn reviewed_sibling_binding(
    current: &crate::core::lifecycle::TaskRecord,
    dependency: &crate::core::lifecycle::TaskRecord,
    parent: &crate::core::lifecycle::TaskRecord,
    current_metadata: &crate::artifacts::task_docs::TaskMetadata,
    dependency_metadata: &crate::artifacts::task_docs::TaskMetadata,
    record: &Implementation,
) -> bool {
    current.parent_task_uid.as_deref() == Some(parent.task_uid.as_str())
        && dependency.parent_task_uid.as_deref() == Some(parent.task_uid.as_str())
        && parent.feature_uid == current.feature_uid
        && parent.subtask_uids.contains(&current.task_uid)
        && parent.subtask_uids.contains(&dependency.task_uid)
        && current.dependency_task_uids.contains(&dependency.task_uid)
        && dependency.planning_item_uid.as_deref() == Some(dependency_metadata.uid.as_str())
        && current.planning_item_uid.as_deref() == Some(current_metadata.uid.as_str())
        && current_metadata.parent_task_uid.as_deref() == parent.planning_item_uid.as_deref()
        && dependency_metadata.parent_task_uid.as_deref() == parent.planning_item_uid.as_deref()
        && current_metadata
            .dependency_uids
            .contains(&dependency_metadata.uid)
        && dependency_metadata.batch_uid == current_metadata.batch_uid
        && dependency_metadata.parent_task_uid == current_metadata.parent_task_uid
        && dependency.parent_task_uid == current.parent_task_uid
        && dependency.feature_uid == current.feature_uid
        && dependency.phase == crate::core::lifecycle::TaskPhase::Done
        && dependency.code_review.as_ref().is_some_and(|receipt| {
            receipt.decision == crate::core::lifecycle::GateDecision::Approved
        })
        && dependency.runtime_qa.as_ref().is_some_and(|receipt| {
            receipt.decision == crate::core::lifecycle::GateDecision::Approved
        })
        && dependency.spec_reconciliation.is_some()
        && dependency
            .reviewed_code_head_sha
            .as_deref()
            .is_some_and(|head| record.verified_head.as_deref() == Some(head))
        && record.task_uid.as_deref() == Some(dependency_metadata.uid.as_str())
        && record.status == ImplementationStatus::AwaitingApproval
        && record.pr_url.is_none()
        && record.pr_state.is_none()
        && record.merged_commit.is_none()
}
