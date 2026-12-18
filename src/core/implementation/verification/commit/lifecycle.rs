use super::*;
pub(super) fn candidate_diff_sha256(
    planning_store: Option<&crate::artifacts::planning_store::PlanningStore>,
    dir: &Path,
    state: &Implementation,
    runner: &Runner,
) -> anyhow::Result<Option<String>> {
    if planning_store.is_none() || state.task_uid.is_none() {
        return Ok(None);
    }
    let diff_path = dir.join("code-review-subject.patch");
    runner.git_to_file_bounded(
        &state.task_repository,
        &["diff", "--binary", &format!("{}...HEAD", state.base_commit)],
        &diff_path,
        super::super::MAX_REVIEW_DIFF_BYTES,
    )?;
    Ok(Some(format!(
        "{:x}",
        sha2::Sha256::digest(std::fs::read(diff_path)?)
    )))
}

pub(super) fn record_implementation_finished(
    planning_store: Option<&crate::artifacts::planning_store::PlanningStore>,
    planning_item_uid: Option<&str>,
    code_sha256: Option<&str>,
) -> anyhow::Result<()> {
    if let (Some(planning_store), Some(planning_item_uid), Some(code_sha256)) =
        (planning_store, planning_item_uid, code_sha256)
    {
        super::super::super::lifecycle::record_implementation_finished(
            planning_store,
            planning_item_uid,
            code_sha256,
        )?;
    }
    Ok(())
}
