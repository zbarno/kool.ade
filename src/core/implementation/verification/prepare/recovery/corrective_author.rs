use super::*;

pub(super) fn candidate_author_if_required(
    planning_store: Option<&crate::artifacts::planning_store::PlanningStore>,
    state: &Implementation,
    candidate: &super::AcceptedCandidate,
) -> anyhow::Result<Option<crate::harness::ReviewExecutionIdentity>> {
    let required = if let Some(planning_store) = planning_store
        && let Some(task_uid) = state.task_uid.as_deref()
        && let Some(task) = crate::core::lifecycle::LifecycleStore::new(planning_store)
            .task_for_planning_item(task_uid)?
    {
        task.corrective_plan.is_some()
            && matches!(
                task.phase,
                crate::core::lifecycle::TaskPhase::Repairing
                    | crate::core::lifecycle::TaskPhase::Running
            )
    } else {
        false
    };
    if !required {
        return Ok(None);
    }
    let author = candidate.corrective_author.as_ref().ok_or_else(|| {
        anyhow::anyhow!(
            "Accepted corrective candidate has no persisted implementation author identity"
        )
    })?;
    Ok(Some(crate::harness::ReviewExecutionIdentity {
        execution_id: author.execution_id.clone(),
        session_id: author.session_id.clone(),
        runtime_qa_screenshot_review: None,
    }))
}

pub(in crate::core::implementation::verification::prepare) fn accepted_corrective_author_identity(
    planning_store: Option<&crate::artifacts::planning_store::PlanningStore>,
    dir: &Path,
    state: &Implementation,
    runner: &Runner,
    user_context: Option<&str>,
    latest_decision_uid: Option<&str>,
) -> anyhow::Result<Option<crate::harness::ReviewExecutionIdentity>> {
    let Some(planning_store) = planning_store else {
        return Ok(None);
    };
    let Some(task_uid) = state.task_uid.as_deref() else {
        return Ok(None);
    };
    let Some(task) = crate::core::lifecycle::LifecycleStore::new(planning_store)
        .task_for_planning_item(task_uid)?
    else {
        return Ok(None);
    };
    if task.corrective_plan.is_none()
        || !matches!(
            task.phase,
            crate::core::lifecycle::TaskPhase::Repairing
                | crate::core::lifecycle::TaskPhase::Running
        )
    {
        return Ok(None);
    }
    let approved_reference =
        super::super::super::approved_reference::for_task(Some(planning_store), state)?;
    let (expected_binding, expected_revision) = super::binding(
        runner,
        dir,
        state,
        approved_reference.as_deref(),
        user_context,
        latest_decision_uid,
    )?;
    let candidate = super::AcceptedCandidate::load(dir, &expected_binding, &expected_revision)?
        .ok_or_else(|| anyhow::anyhow!("Accepted corrective candidate disappeared"))?;
    let author = candidate.corrective_author.ok_or_else(|| {
        anyhow::anyhow!(
            "Accepted corrective candidate has no persisted implementation author identity"
        )
    })?;
    Ok(Some(crate::harness::ReviewExecutionIdentity {
        execution_id: author.execution_id,
        session_id: author.session_id,
        runtime_qa_screenshot_review: None,
    }))
}
