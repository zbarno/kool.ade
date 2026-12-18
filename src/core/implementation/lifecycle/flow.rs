use super::*;
mod corrective_recovery;
mod finalize;
mod policy;
mod qa_dispatch;
#[cfg(test)]
#[path = "flow/tests.rs"]
mod tests;

pub(in crate::core::implementation::lifecycle) use policy::{
    author_correction_budget_blocked, author_correction_selected, correction_publication_mode,
    ensure_direction_candidate_changed, exhausted_author_dispatch_blocked, review_retry_allowed,
};

// These scoped parameters mirror the lifecycle entry point and are forwarded
// to focused helpers without widening their access to lifecycle state.
#[allow(clippy::too_many_arguments)]
pub(in crate::core::implementation) fn execute(
    context: LifecycleExecutionContext<'_>,
    repo: &Path,
    dir: &Path,
    state: &mut Implementation,
    harness: &dyn AiHarness,
    runner: &Runner,
    qa_author_dispatch_validated: &mut bool,
    policy: ExecutionPolicy<'_>,
) -> anyhow::Result<()> {
    let planning_store = context.planning_store;
    let publication_mode = policy.publication_mode;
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
    let lifecycle_task =
        qa_dispatch::load_and_reconcile(planning_store, dir, repo, state, &policy, runner)?;
    let qa_stage = qa_dispatch::validate(
        planning_store,
        repo,
        dir,
        state,
        lifecycle_task.as_ref(),
        &policy,
        runner,
        qa_author_dispatch_validated,
        review_refresh_resume,
    )?;
    let qa_author_correction = qa_stage == Some(QaCorrectionStage::Author);
    let qa_reviewer_recovery = qa_stage == Some(QaCorrectionStage::ReviewerRecovery);
    // Verification can advance a saved candidate from Repairing to ReReview.
    // Keep the entry snapshot so fresh author work is not mistaken for recovery.
    let saved_candidate_pending_at_entry =
        corrective_recovery::saved_candidate_pending(lifecycle_task.as_ref(), state);
    let corrective_reviewer_only = corrective_recovery::is_re_review(lifecycle_task.as_ref())
        || saved_candidate_pending_at_entry;
    let publication_mode = correction_publication_mode(qa_stage.is_some(), publication_mode);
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
    let author_correction = author_correction_selected(
        direction_correction,
        exhausted_repair_correction,
        qa_author_correction,
    );
    let review_unable_retry_proof = if review_retry_allowed(author_correction, qa_reviewer_recovery)
    {
        super::code_review::resume_review_unable_without_verification(
            planning_store,
            dir,
            state,
            runner,
        )?
    } else {
        None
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
            review_unable_retry_resume || corrective_reviewer_only,
        )
    {
        anyhow::bail!("Lifecycle repair budget is exhausted; author dispatch is blocked");
    }
    if (!review_refresh_resume && !review_unable_retry_resume) || qa_reviewer_recovery {
        if author_correction {
            let task = lifecycle_task.as_ref().expect("direction correction task");
            anyhow::ensure!(
                !author_correction_budget_blocked(
                    task.repair_budget_exhausted(),
                    qa_author_correction,
                    exhausted_repair_correction,
                ),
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
        let reviewer_recovery_head = if qa_reviewer_recovery {
            let expected = state
                .verified_head
                .as_deref()
                .ok_or_else(|| anyhow::anyhow!("QA correction verified head is missing"))?;
            anyhow::ensure!(
                state.verified_head.as_deref() == Some(expected)
                    && runner.git(&state.task_repository, &["rev-parse", "HEAD"])? == expected,
                "Sibling integration changed the verified QA correction candidate"
            );
            Some(expected.to_owned())
        } else {
            None
        };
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
            lifecycle_task.as_ref().is_some_and(|task| {
                task.phase == crate::core::lifecycle::TaskPhase::Repairing || qa_stage.is_some()
            }) || corrective_reviewer_only,
            qa_reviewer_recovery || corrective_reviewer_only,
        )?;
        resume_saved_candidate_if_pending(saved_candidate_pending_at_entry, || {
            corrective_recovery::resume_saved_candidate(
                planning_store,
                lifecycle_task.as_ref(),
                dir,
                state,
                runner,
                policy.latest_decision_uid,
                policy.validated_direction,
            )
        })?;
        if let Some(prior_head) = prior_reviewed_head {
            ensure_direction_candidate_changed(&prior_head, state.verified_head.as_deref())?;
        }
        if qa_author_correction {
            let authorized_head = lifecycle_task
                .as_ref()
                .and_then(|task| task.qa_correction_authorization.as_ref())
                .map(|authorization| authorization.reviewed_head_sha.as_str())
                .expect("validated QA correction authorization");
            ensure_direction_candidate_changed(authorized_head, state.verified_head.as_deref())?;
        }
        if let Some(expected_head) = reviewer_recovery_head {
            anyhow::ensure!(
                state.verified_head.as_deref() == Some(expected_head.as_str()),
                "QA reviewer recovery changed the verified candidate"
            );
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
    // Verification recovery can restore an accepted corrective candidate and
    // advance its task from Repairing to a fresh review phase. Resolve the
    // saved author against that refreshed phase, not only the entry snapshot.
    let corrective_review_subject = corrective_recovery::saved_author_required(
        corrective_reviewer_only,
        corrective_recovery::is_re_review(lifecycle_task.as_ref()),
    );
    if qa_stage.is_some() {
        let task = lifecycle_task
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("QA correction lifecycle task disappeared"))?;
        anyhow::ensure!(
            qa_correction_dispatch::stage(task, state.status)
                == Some(QaCorrectionStage::ReviewerRecovery),
            "QA correction did not reach its fresh-review lifecycle phase"
        );
        qa_correction_dispatch::validate_bindings(
            planning_store,
            repo,
            state,
            task,
            policy.latest_decision_uid,
            policy.validated_direction,
        )?;
    }
    let author_identity = if corrective_review_subject {
        let saved = super::code_review::verified_saved_author_identity(dir, state)?;
        if let Some(proof) = review_unable_retry_proof.as_ref() {
            let retry =
                super::code_review::verified_author_identity(dir, state, harness, Some(proof))?;
            anyhow::ensure!(
                retry.execution_id == saved.execution_id && retry.session_id == saved.session_id,
                "Review retry author does not match the saved verified author identity"
            );
        }
        saved
    } else if qa_stage.is_some() {
        super::code_review::verified_qa_correction_author_identity(dir, state)?
    } else {
        super::code_review::verified_author_identity_for_review(
            dir,
            state,
            lifecycle_task.as_ref(),
            harness,
            review_unable_retry_proof.as_ref(),
            runner,
        )?
    };
    let review_result = super::code_review::review_verified_with_retry_proof(
        Some(planning_store),
        dir,
        state,
        lifecycle_task.as_ref(),
        harness,
        runner,
        Some(&author_identity),
        review_unable_retry_proof.as_ref(),
    );
    let review_result = match persist_lifecycle_review_result(review_result, |proof| {
        super::code_review::persist_lifecycle_review(
            planning_store,
            dir,
            state,
            runner,
            Some(&author_identity),
            proof,
            review_unable_retry_proof.as_ref(),
        )?;
        Ok(())
    })? {
        LifecycleReviewResult::Expired(error) => return Err(error),
        LifecycleReviewResult::Verdict(result) => result,
    };
    finalize::finish(
        planning_store,
        repo,
        dir,
        state,
        harness,
        runner,
        &policy,
        publication_mode,
        review_refresh_resume,
        review_result,
    )
}

fn resume_saved_candidate_if_pending(
    pending_at_entry: bool,
    resume: impl FnOnce() -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    if pending_at_entry {
        resume()?;
    }
    Ok(())
}
