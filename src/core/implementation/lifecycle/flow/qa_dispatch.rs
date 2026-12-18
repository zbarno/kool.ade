use super::*;

// Validation forwards the existing scoped lifecycle inputs to authorization
// checks; keeping them explicit avoids an unrelated broad context object.
#[allow(clippy::too_many_arguments)]
pub(super) fn validate(
    planning_store: &PlanningStore,
    repo: &Path,
    dir: &Path,
    state: &Implementation,
    lifecycle_task: Option<&crate::core::lifecycle::TaskRecord>,
    policy: &ExecutionPolicy<'_>,
    runner: &Runner,
    author_dispatch_validated: &mut bool,
    review_refresh_resume: bool,
) -> anyhow::Result<Option<QaCorrectionStage>> {
    let qa_stage = lifecycle_task
        .as_ref()
        .and_then(|task| qa_correction_stage(task, state.status));
    if let Some(stage) = qa_stage {
        let task = lifecycle_task
            .as_ref()
            .expect("stage requires lifecycle task");
        match stage {
            QaCorrectionStage::Author => {
                anyhow::ensure!(
                    !review_refresh_resume,
                    "Authorized QA author correction cannot resume as a reviewer-only refresh"
                );
                qa_correction_dispatch::validate_author(
                    planning_store,
                    dir,
                    repo,
                    state,
                    task,
                    policy.latest_decision_uid,
                    policy.validated_direction,
                    runner,
                )?;
                *author_dispatch_validated = true;
            }
            QaCorrectionStage::ReviewerRecovery => {
                qa_correction_dispatch::validate_reviewer_recovery(
                    planning_store,
                    repo,
                    state,
                    task,
                    policy.latest_decision_uid,
                    policy.validated_direction,
                    runner,
                )?;
            }
        }
    }
    Ok(qa_stage)
}

pub(super) fn load_and_reconcile(
    planning_store: &PlanningStore,
    dir: &Path,
    repository_cache: &Path,
    state: &mut Implementation,
    policy: &ExecutionPolicy<'_>,
    runner: &Runner,
) -> anyhow::Result<Option<crate::core::lifecycle::TaskRecord>> {
    let mut task = load_task(planning_store, state)?;
    if let Some(current) = task.as_ref()
        && super::super::qa_correction_dispatch::reconcile_verified_handoff(
            super::super::qa_correction_dispatch::VerifiedHandoffContext {
                planning_store,
                dir,
                repository_cache,
                state,
                task: current,
                policy_latest_uid: policy.latest_decision_uid,
                validated_direction: policy.validated_direction,
                runner,
            },
        )?
    {
        task = load_task(planning_store, state)?;
    }
    Ok(task)
}

fn load_task(
    planning_store: &PlanningStore,
    state: &Implementation,
) -> anyhow::Result<Option<crate::core::lifecycle::TaskRecord>> {
    state
        .task_uid
        .as_deref()
        .map(|task_uid| {
            crate::core::lifecycle::LifecycleStore::new(planning_store)
                .task_for_planning_item(task_uid)
        })
        .transpose()
        .map(Option::flatten)
        .map_err(Into::into)
}
