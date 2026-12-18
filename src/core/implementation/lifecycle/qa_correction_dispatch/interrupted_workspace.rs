use super::super::*;
use serde::{Deserialize, Serialize};

const INTERRUPTED_WORKSPACE_FILE: &str = "qa-correction-interrupted-workspace.json";
const MAX_RECEIPT_BYTES: u64 = 16 * 1024;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct InterruptedWorkspaceV1 {
    schema_version: u8,
    lifecycle_task_uid: String,
    planning_item_uid: String,
    approved_plan_sha256: String,
    operator_decision_uid: String,
    reviewed_head_sha: String,
    branch: String,
    workspace_revision: String,
}

pub(in crate::core::implementation) fn record_failed_workspace(
    planning_store: &PlanningStore,
    dir: &Path,
    state: &Implementation,
    runner: &Runner,
    author_dispatch_validated: bool,
) -> anyhow::Result<()> {
    if !author_dispatch_validated
        || !matches!(
            state.status,
            ImplementationStatus::Implementing | ImplementationStatus::Verifying
        )
    {
        return Ok(());
    }
    let Some(planning_item_uid) = state.task_uid.as_deref() else {
        return Ok(());
    };
    let Some(task) = crate::core::lifecycle::LifecycleStore::new(planning_store)
        .task_for_planning_item(planning_item_uid)?
    else {
        return Ok(());
    };
    if !task.has_active_qa_correction() {
        return Ok(());
    }
    let Some(authorization) = task.qa_correction_authorization.as_ref() else {
        return Ok(());
    };
    if task.phase != crate::core::lifecycle::TaskPhase::Running
        || task.planning_item_uid.as_deref() != Some(planning_item_uid)
        || task.task_uid != authorization.task_uid
        || task.approved_plan_sha256 != authorization.approved_plan_sha256
        || state.verified_head.as_deref() != Some(authorization.reviewed_head_sha.as_str())
    {
        return Ok(());
    }
    anyhow::ensure!(
        runner.git(&state.task_repository, &["rev-parse", "HEAD"])?
            == authorization.reviewed_head_sha
            && runner.git(&state.task_repository, &["symbolic-ref", "--short", "HEAD"])?
                == state.branch,
        "Interrupted QA author work no longer matches the approved head and branch"
    );
    let workspace_revision =
        crate::core::implementation::verification::checkpoint::workspace_revision(
            runner,
            dir,
            &state.task_repository,
        )?;
    let receipt = InterruptedWorkspaceV1 {
        schema_version: 1,
        lifecycle_task_uid: task.task_uid,
        planning_item_uid: planning_item_uid.to_owned(),
        approved_plan_sha256: authorization.approved_plan_sha256.clone(),
        operator_decision_uid: authorization.operator_decision_uid.clone(),
        reviewed_head_sha: authorization.reviewed_head_sha.clone(),
        branch: state.branch.clone(),
        workspace_revision,
    };
    crate::artifacts::atomic_write_bytes(
        &dir.join(INTERRUPTED_WORKSPACE_FILE),
        &serde_json::to_vec(&receipt)?,
    )?;
    Ok(())
}

pub(super) fn validate_resume_work(
    dir: &Path,
    state: &Implementation,
    authorization: &crate::core::lifecycle::QaCorrectionAuthorizationV1,
    runner: &Runner,
) -> anyhow::Result<()> {
    let status = runner.git(
        &state.task_repository,
        &["status", "--porcelain", "--untracked-files=all"],
    )?;
    let clean = status.is_empty();
    if clean {
        return Ok(());
    }
    anyhow::ensure!(
        state.status == ImplementationStatus::Preparing
            && has_explicit_resume_marker(dir, &state.detail)?,
        "QA correction checkout contains unrelated changes; only explicitly identified interrupted work can be resumed"
    );
    let receipt = load(dir)?;
    let revision = crate::core::implementation::verification::checkpoint::workspace_revision(
        runner,
        dir,
        &state.task_repository,
    )?;
    anyhow::ensure!(
        resume_work_is_identified(
            clean,
            state.status,
            true,
            receipt_matches(&receipt, state, authorization, &revision),
        ) && runner.git(&state.task_repository, &["rev-parse", "HEAD"])?
            == authorization.reviewed_head_sha
            && runner.git(&state.task_repository, &["symbolic-ref", "--short", "HEAD"])?
                == state.branch,
        "QA correction workspace differs from its identified interrupted work snapshot"
    );
    Ok(())
}

fn resume_work_is_identified(
    clean: bool,
    status: ImplementationStatus,
    explicit_resume: bool,
    receipt_matches: bool,
) -> bool {
    clean || (status == ImplementationStatus::Preparing && explicit_resume && receipt_matches)
}

fn receipt_matches(
    receipt: &InterruptedWorkspaceV1,
    state: &Implementation,
    authorization: &crate::core::lifecycle::QaCorrectionAuthorizationV1,
    workspace_revision: &str,
) -> bool {
    receipt.schema_version == 1
        && state.task_uid.as_deref() == Some(receipt.planning_item_uid.as_str())
        && receipt.lifecycle_task_uid == authorization.task_uid
        && receipt.planning_item_uid == state.task_uid.as_deref().unwrap_or_default()
        && receipt.approved_plan_sha256 == authorization.approved_plan_sha256
        && receipt.operator_decision_uid == authorization.operator_decision_uid
        && receipt.reviewed_head_sha == authorization.reviewed_head_sha
        && receipt.branch == state.branch
        && receipt.workspace_revision == workspace_revision
}

fn has_explicit_resume_marker(dir: &Path, detail: &str) -> anyhow::Result<bool> {
    let Some((file_name, prior_detail)) = detail
        .strip_prefix("Resume accepted; the previous failure is preserved in ")
        .and_then(|rest| rest.split_once("\nPrevious failure detail:\n"))
    else {
        return Ok(false);
    };
    let Some(file_name) = file_name.strip_suffix('.') else {
        return Ok(false);
    };
    let Some(timestamp) = file_name.strip_suffix("-resume-context.txt") else {
        return Ok(false);
    };
    if timestamp.parse::<i64>().is_err() || prior_detail.trim().is_empty() {
        return Ok(false);
    }
    let context_path = dir.join(file_name);
    if !is_bounded_regular_file(&context_path, MAX_RECEIPT_BYTES)? {
        return Ok(false);
    }
    let intent_path = dir.join(format!("{timestamp}-explicit-resume-intent"));
    if !is_bounded_regular_file(&intent_path, 64)? {
        return Ok(false);
    }
    Ok(std::fs::read(intent_path)? == b"operator-resume-v1")
}

fn is_bounded_regular_file(path: &Path, max_bytes: u64) -> anyhow::Result<bool> {
    let metadata = match std::fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error.into()),
    };
    Ok(metadata.is_file() && !metadata.file_type().is_symlink() && metadata.len() <= max_bytes)
}

fn load(dir: &Path) -> anyhow::Result<InterruptedWorkspaceV1> {
    let path = dir.join(INTERRUPTED_WORKSPACE_FILE);
    let metadata = std::fs::symlink_metadata(&path)?;
    anyhow::ensure!(
        metadata.is_file()
            && !metadata.file_type().is_symlink()
            && metadata.len() <= MAX_RECEIPT_BYTES,
        "Interrupted QA correction workspace receipt is invalid"
    );
    Ok(serde_json::from_slice(&std::fs::read(path)?)?)
}

#[cfg(test)]
#[path = "interrupted_workspace_tests.rs"]
mod tests;
