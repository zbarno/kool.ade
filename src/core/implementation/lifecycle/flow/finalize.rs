use super::*;

// These are the existing lifecycle inputs needed to finalize a review and
// publish its result; keeping them explicit avoids broadening helper state.
#[allow(clippy::too_many_arguments)]
pub(super) fn finish(
    planning_store: &PlanningStore,
    repo: &Path,
    dir: &Path,
    state: &mut Implementation,
    harness: &dyn AiHarness,
    runner: &Runner,
    policy: &ExecutionPolicy<'_>,
    publication_mode: PublicationMode,
    review_refresh_resume: bool,
    review_result: anyhow::Result<()>,
) -> anyhow::Result<()> {
    if review_refresh_resume {
        crate::core::implementation::clear_code_review_refresh_resume(dir)?;
        if review_result.is_ok() {
            return publication::hold_for_review(dir, state);
        }
        save(dir, state)?;
    }
    review_result?;
    if let Some(task_uid) = state.task_uid.as_deref()
        && let Some(task) = crate::core::lifecycle::LifecycleStore::new(planning_store)
            .task_for_planning_item(task_uid)?
        && task.parent_task_uid.is_some()
    {
        state.auto_merge = false;
        state.merged_commit = None;
        state.pr_url = None;
        state.pr_state = None;
        state.status = ImplementationStatus::AwaitingApproval;
        if !state
            .detail
            .contains("Verified subtask retained for its standalone parent")
        {
            state.detail.push_str(
                "\nVerified subtask retained for its standalone parent; its changes will be integrated and re-reviewed in the parent task. Subtasks do not create separate pull requests.",
            );
        }
        return save(dir, state);
    }
    if state.status == ImplementationStatus::Completed {
        return Ok(());
    }
    match publication_mode {
        PublicationMode::HoldForReview => {
            runner.update(
                "Verified and saved locally. Auto Publish is off; no remote changes were made.",
            );
            publication::hold_for_review(dir, state)
        }
        PublicationMode::AutoPublish
            if !publication::auto_publish_enabled(policy.auto_publish_gate) =>
        {
            runner.update(
                "Auto Publish was turned off before publication. Verified work is saved locally.",
            );
            publication::hold_for_review(dir, state)
        }
        PublicationMode::AutoPublish => {
            integration::auto_publish(repo, dir, state, harness, runner, policy)
        }
        PublicationMode::CreatePullRequest => {
            prepare_and_publish(planning_store, repo, dir, state, harness, runner, policy)
        }
    }
}
