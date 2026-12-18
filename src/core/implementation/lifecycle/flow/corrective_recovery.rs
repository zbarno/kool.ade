use super::*;

pub(super) fn is_re_review(task: Option<&crate::core::lifecycle::TaskRecord>) -> bool {
    task.is_some_and(|task| {
        matches!(
            task.phase,
            crate::core::lifecycle::TaskPhase::AwaitingReview
                | crate::core::lifecycle::TaskPhase::ReReview
                | crate::core::lifecycle::TaskPhase::AwaitingRuntimeQa
        ) && (task.corrective_plan.is_some()
            || task
                .consolidated_repair
                .as_ref()
                .is_some_and(|authorization| authorization.corrective_plan.is_some()))
    })
}

pub(super) fn saved_author_required(
    entry_candidate_pending: bool,
    refreshed_corrective_review: bool,
) -> bool {
    entry_candidate_pending || refreshed_corrective_review
}

pub(super) fn saved_candidate_pending(
    task: Option<&crate::core::lifecycle::TaskRecord>,
    state: &Implementation,
) -> bool {
    task.is_some_and(|task| {
        if !matches!(
            task.phase,
            crate::core::lifecycle::TaskPhase::Repairing
                | crate::core::lifecycle::TaskPhase::Running
        ) || task.corrective_plan.is_none()
        {
            return false;
        }
        let Some(planning_item_uid) = task.planning_item_uid.as_deref() else {
            return false;
        };
        if state.task_uid.as_deref() != Some(planning_item_uid) {
            return false;
        }
        let Some(authorization) = task.consolidated_repair.as_ref().filter(|authorization| {
            authorization.consumed
                && authorization.task_uid == task.task_uid
                && authorization.corrective_plan.is_some()
        }) else {
            return false;
        };
        // Explicit Resume resets status to Preparing. In either eligible
        // status, only the exact task's verified head distinct from the
        // consumed grant's rejected review can be the interrupted result.
        matches!(
            state.status,
            ImplementationStatus::ReadyToPublish | ImplementationStatus::Preparing
        ) && task.corrective_plan.as_ref().is_some_and(|plan| {
            plan.rejected_head_sha == authorization.reviewed_head_sha
                && resumed_candidate_head_is_new(
                    state.verified_head.as_deref(),
                    Some(authorization.reviewed_head_sha.as_str()),
                )
        })
    })
}

pub(super) fn resumed_candidate_head_is_new(
    verified_head: Option<&str>,
    rejected_head: Option<&str>,
) -> bool {
    verified_head.is_some() && rejected_head.is_some() && verified_head != rejected_head
}

pub(super) fn resume_saved_candidate(
    planning_store: &PlanningStore,
    lifecycle_task: Option<&crate::core::lifecycle::TaskRecord>,
    dir: &Path,
    state: &mut Implementation,
    runner: &Runner,
    latest_decision_uid: Option<&str>,
    validated_direction: Option<&crate::core::planning_work::TaskDecisionRecordV1>,
) -> anyhow::Result<()> {
    if !matches!(
        state.status,
        ImplementationStatus::ReadyToPublish | ImplementationStatus::Preparing
    ) || !lifecycle_task.is_some_and(|task| {
        matches!(
            task.phase,
            crate::core::lifecycle::TaskPhase::Repairing
                | crate::core::lifecycle::TaskPhase::Running
        ) && task.corrective_plan.is_some()
    }) {
        return Ok(());
    }
    let task = lifecycle_task.expect("checked above");
    anyhow::ensure!(
        task.consolidated_repair.is_some(),
        "saved corrective candidate has no repair grant"
    );
    anyhow::ensure!(
        super::super::consolidated_repair_dispatch::saved_candidate_authorized(
            planning_store,
            task,
            state,
            latest_decision_uid,
            validated_direction,
        )?,
        "Saved corrective candidate no longer matches its current plan approval"
    );
    crate::core::implementation::code_review::verified_saved_author_identity(dir, state)?;
    anyhow::ensure!(
        super::super::resume_saved_corrective_candidate(planning_store, dir, state, runner)?,
        "Saved corrective candidate lifecycle state changed during recovery"
    );
    Ok(())
}
