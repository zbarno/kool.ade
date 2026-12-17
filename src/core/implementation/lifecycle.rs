use super::*;
use crate::artifacts::planning_store::PlanningStore;

mod consolidated_repair_dispatch;
mod pull_request;
mod review_result;
mod task_progress;
use consolidated_repair_dispatch::authorized as consolidated_repair_dispatch_authorized;

use pull_request::prepare_and_publish;
#[cfg(test)]
use pull_request::reopen_if_publication_head_changed;
use review_result::{LifecycleReviewResult, persist_lifecycle_review_result};
pub(in crate::core::implementation) use task_progress::record_implementation_finished;

#[cfg(test)]
#[path = "lifecycle/tests.rs"]
mod tests;

pub(super) struct LifecycleExecutionContext<'a> {
    pub(super) planning_store: &'a PlanningStore,
    pub(super) state_root: &'a Path,
}

fn exhausted_author_dispatch_blocked(
    exhausted: bool,
    validated_consolidated_authorization: bool,
    review_only_resume: bool,
) -> bool {
    exhausted && !validated_consolidated_authorization && !review_only_resume
}

pub(super) fn execute(
    context: LifecycleExecutionContext<'_>,
    repo: &Path,
    dir: &Path,
    state: &mut Implementation,
    harness: &dyn AiHarness,
    runner: &Runner,
    policy: ExecutionPolicy<'_>,
) -> anyhow::Result<()> {
    let planning_store = context.planning_store;
    let publication_mode = policy.publication_mode;
    let auto_publish_gate = policy.auto_publish_gate;
    let review_refresh_resume = crate::core::implementation::load_code_review_refresh_for_state(
        dir,
        state.verified_head.as_deref(),
    )?
    .is_some();
    if review_refresh_resume {
        super::code_review::validate_review_retry_inputs(dir, state, runner)?;
    }
    if !review_refresh_resume
        && publication_mode == PublicationMode::CreatePullRequest
        && publication::implementation_is_done(planning_store, state)?
    {
        // PR work resumes from frozen Done evidence. Re-running an author and
        // reviewer here would attempt to mutate an already completed task.
        return prepare_and_publish(planning_store, repo, dir, state, harness, runner, &policy);
    }
    let lifecycle_task = state
        .task_uid
        .as_deref()
        .map(|task_uid| {
            crate::core::lifecycle::LifecycleStore::new(planning_store)
                .task_for_planning_item(task_uid)
        })
        .transpose()?
        .flatten();
    let exhausted_repair_correction = !review_refresh_resume
        && lifecycle_task.as_ref().is_some_and(|task| {
            task.phase == crate::core::lifecycle::TaskPhase::Repairing
                && task.repair_budget_exhausted()
        })
        && consolidated_repair_dispatch_authorized(
            planning_store,
            lifecycle_task.as_ref().expect("checked above"),
            state,
            policy.latest_decision_uid,
            policy.validated_direction,
        )?;
    let direction_correction = !review_refresh_resume
        && lifecycle_task.as_ref().is_some_and(|task| {
            task.phase == crate::core::lifecycle::TaskPhase::Repairing
                && !task.repair_budget_exhausted()
        })
        && super::code_review::has_fresh_explicit_direction(
            planning_store,
            dir,
            state,
            lifecycle_task.as_ref().expect("checked above"),
            policy.latest_decision_uid,
        )?;
    let author_correction = direction_correction || exhausted_repair_correction;
    let review_unable_retry_proof = if author_correction {
        None
    } else {
        super::code_review::resume_review_unable_without_verification(
            planning_store,
            dir,
            state,
            runner,
        )?
    };
    let review_unable_retry_resume = review_unable_retry_proof.is_some();
    let exhausted_repair = lifecycle_task.as_ref().is_some_and(|task| {
        task.phase == crate::core::lifecycle::TaskPhase::Repairing && task.repair_budget_exhausted()
    });
    if !review_refresh_resume
        && !author_correction
        && exhausted_author_dispatch_blocked(
            exhausted_repair,
            exhausted_repair_correction,
            review_unable_retry_resume,
        )
    {
        anyhow::bail!("Lifecycle repair budget is exhausted; author dispatch is blocked");
    }
    if !review_refresh_resume && !review_unable_retry_resume {
        if author_correction {
            let task = lifecycle_task.as_ref().expect("direction correction task");
            anyhow::ensure!(
                !task.repair_budget_exhausted() || exhausted_repair_correction,
                "Lifecycle repair budget is exhausted; author dispatch is blocked"
            );
            anyhow::ensure!(
                super::code_review::task_spec_matches_state(task, state)?,
                "Implementation task contents differ from the approved lifecycle task"
            );
        }
        let prior_reviewed_head = author_correction
            .then(|| {
                lifecycle_task
                    .as_ref()
                    .and_then(|task| task.reviewed_code_head_sha.as_deref())
            })
            .flatten()
            .map(str::to_owned);
        if dir.join("base-reconciliation.json").exists() {
            super::initial_reconciliation::prepare(
                repo,
                dir,
                state,
                harness,
                runner,
                policy.user_context,
                policy.accrual.as_ref(),
            )?;
        }
        integration::integrate_reviewed_dependencies(
            planning_store,
            context.state_root,
            repo,
            dir,
            state,
            runner,
        )?;
        integration::integrate_subtasks(
            planning_store,
            context.state_root,
            repo,
            dir,
            state,
            runner,
        )?;
        verification::prepare_verified(
            Some(planning_store),
            repo,
            policy.verification_activity_root(repo),
            dir,
            state,
            harness,
            runner,
            policy.user_context,
            policy.latest_decision_uid,
            policy.validated_direction,
            policy.accrual.as_ref(),
            policy.computer_use,
            author_correction,
            lifecycle_task
                .as_ref()
                .is_some_and(|task| task.phase == crate::core::lifecycle::TaskPhase::Repairing),
        )?;
        if let Some(prior_head) = prior_reviewed_head {
            ensure_direction_candidate_changed(&prior_head, state.verified_head.as_deref())?;
        }
    }
    let lifecycle_task = state
        .task_uid
        .as_deref()
        .map(|task_uid| {
            crate::core::lifecycle::LifecycleStore::new(planning_store)
                .task_for_planning_item(task_uid)
        })
        .transpose()?
        .flatten();
    let author_identity = super::code_review::verified_author_identity(
        dir,
        state,
        harness,
        review_unable_retry_proof.as_ref(),
    )?;
    let review_result = super::code_review::review_verified(
        Some(planning_store),
        dir,
        state,
        lifecycle_task.as_ref(),
        harness,
        runner,
        Some(&author_identity),
    );
    let review_result = match persist_lifecycle_review_result(review_result, || {
        super::code_review::persist_lifecycle_review(
            planning_store,
            dir,
            state,
            runner,
            Some(&author_identity),
            review_unable_retry_proof.as_ref(),
        )?;
        Ok(())
    })? {
        LifecycleReviewResult::Expired(error) => return Err(error),
        LifecycleReviewResult::Verdict(result) => result,
    };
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
        PublicationMode::AutoPublish if !publication::auto_publish_enabled(auto_publish_gate) => {
            runner.update(
                "Auto Publish was turned off before publication. Verified work is saved locally.",
            );
            publication::hold_for_review(dir, state)
        }
        PublicationMode::AutoPublish => {
            integration::auto_publish(repo, dir, state, harness, runner, &policy)
        }
        PublicationMode::CreatePullRequest => {
            prepare_and_publish(planning_store, repo, dir, state, harness, runner, &policy)
        }
    }
}

fn ensure_direction_candidate_changed(
    prior_head: &str,
    candidate_head: Option<&str>,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        candidate_head.is_some_and(|head| head != prior_head),
        "The explicit implementation direction produced no changed candidate; refusing to redispatch the unchanged review"
    );
    Ok(())
}
