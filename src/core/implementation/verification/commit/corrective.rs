use super::*;

pub(super) fn persist_author_if_required(
    planning_store: Option<&crate::artifacts::planning_store::PlanningStore>,
    dir: &Path,
    state: &Implementation,
    report: &Report,
    author: Option<&crate::harness::ReviewExecutionIdentity>,
) -> anyhow::Result<()> {
    let Some(task) = planning_store
        .zip(state.task_uid.as_deref())
        .map(|(planning_store, task_uid)| {
            crate::core::lifecycle::LifecycleStore::new(planning_store)
                .task_for_planning_item(task_uid)
        })
        .transpose()?
        .flatten()
        .filter(|task| {
            task.corrective_plan.is_some()
                && matches!(
                    task.phase,
                    crate::core::lifecycle::TaskPhase::Repairing
                        | crate::core::lifecycle::TaskPhase::Running
                )
                && task
                    .consolidated_repair
                    .as_ref()
                    .is_some_and(|authorization| authorization.consumed)
        })
    else {
        return Ok(());
    };
    let author = author.ok_or_else(|| {
        anyhow::anyhow!(
            "Corrective implementation cannot advance without its implementation author identity"
        )
    })?;
    crate::core::implementation::code_review::persist_verified_author_identity(
        dir,
        state
            .verified_head
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("Corrective implementation verified head is missing"))?,
        &serde_json::to_vec_pretty(report)?,
        author,
    )?;
    anyhow::ensure!(
        task.consolidated_repair
            .as_ref()
            .is_some_and(|authorization| {
                authorization.task_uid == task.task_uid
                    && authorization.approved_plan_sha256 == task.approved_plan_sha256
                    && authorization.corrective_plan.is_some()
            }),
        "Corrective implementation grant changed before author identity persistence"
    );
    Ok(())
}
