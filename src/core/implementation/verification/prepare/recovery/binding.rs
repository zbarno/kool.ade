use super::super::*;
use sha2::{Digest, Sha256};
use std::path::Path;

pub(super) fn fingerprint(
    runner: &Runner,
    dir: &Path,
    state: &Implementation,
    approved_reference: Option<&str>,
    user_context: Option<&str>,
    latest_decision_uid: Option<&str>,
) -> anyhow::Result<(String, String)> {
    let revision = crate::core::implementation::verification::checkpoint::workspace_revision(
        runner,
        dir,
        &state.task_repository,
    )?;
    let mut task = serde_json::json!({
        "task_uid": &state.task_uid,
        "ticket": &state.ticket,
        "ticket_text": digest(state.ticket_text.as_bytes()),
        "branch": &state.branch,
        "source_ref": &state.source_ref,
        "source_commit": &state.source_commit,
        "base": &state.base,
        "base_commit": &state.base_commit,
        "task_repository": state.task_repository.to_string_lossy(),
        "task_repository_kind": state.task_repository_kind,
        "repository_id": &state.repository_id,
        "repository_identity": &state.repository_identity,
        "project_id": &state.project_id,
        "workspace_uid": &state.workspace_uid,
        "approved_specification": digest(state.approved_specification.as_deref().unwrap_or_default().as_bytes()),
        "approved_product_context": digest(state.approved_product_context.as_deref().unwrap_or_default().as_bytes()),
        "completed_dependency_context": digest(state.completed_dependency_context.as_deref().unwrap_or_default().as_bytes()),
        "approved_reference": digest(approved_reference.unwrap_or_default().as_bytes()),
        "user_context": digest(user_context.unwrap_or_default().as_bytes()),
        "latest_decision_uid": latest_decision_uid,
        "auto_merge": state.auto_merge,
        "revision": &revision,
    });
    add_repair_context_identity(&mut task, state.manager_repair_context.as_ref())?;
    Ok((digest(&serde_json::to_vec(&task)?), revision))
}

fn add_repair_context_identity(
    task: &mut serde_json::Value,
    repair: Option<&crate::core::implementation::ManagerRepairContextV1>,
) -> anyhow::Result<()> {
    if let Some(repair) = repair {
        task["manager_repair_context_sha256"] =
            serde_json::Value::String(digest(&serde_json::to_vec(repair)?));
    }
    Ok(())
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

#[cfg(test)]
#[path = "binding_tests.rs"]
mod tests;
