use super::*;
mod binding;
mod corrective_author;
mod explicit_resume;
mod storage;

use crate::core::implementation::report::validate_report;

mod candidate;
mod known_failure;
pub(in crate::core::implementation::verification::prepare) use candidate::{
    AcceptedCandidate, AcceptedInputStale,
};
pub(super) use corrective_author::accepted_corrective_author_identity;
pub(in crate::core::implementation) use explicit_resume::arm_explicit_deadline_resume;
pub(in crate::core::implementation) use explicit_resume::arm_explicit_local_verification_resume;
#[cfg(test)]
pub(in crate::core::implementation::verification::prepare) use explicit_resume::consume_explicit_deadline_resume;
pub(in crate::core::implementation::verification::prepare) use explicit_resume::consume_explicit_resume_for_state;
use explicit_resume::has_intent as explicit_deadline_resume_pending;
pub(in crate::core::implementation::verification::prepare) use known_failure::{
    clear_for_explicit_retry, confirm_feedback_delivery,
    corrective_feedback as known_failure_feedback, record_exit_100 as record_known_test_failure,
};

#[allow(clippy::too_many_arguments)]
pub(super) fn resume_if_present(
    planning_store: Option<&crate::artifacts::planning_store::PlanningStore>,
    activity_root: Option<&Path>,
    dir: &Path,
    state: &mut Implementation,
    runner: &Runner,
    user_context: Option<&str>,
    latest_decision_uid: Option<&str>,
    latest_direction: Option<&crate::core::planning_work::TaskDecisionRecordV1>,
    force_author_correction: bool,
    expected_head: &str,
    correction_baseline: Option<&str>,
) -> anyhow::Result<bool> {
    let approved_reference = super::super::approved_reference::for_task(planning_store, state)?;
    let (binding, revision) = binding(
        runner,
        dir,
        state,
        approved_reference.as_deref(),
        user_context,
        latest_decision_uid,
    )?;
    let Some(mut candidate) = load_for_dispatch(dir, state, &binding, &revision)? else {
        return Ok(false);
    };
    let explicit_resume_pending = explicit_deadline_resume_pending(dir)?;
    if candidate_requires_fail_closed(&candidate, explicit_resume_pending)
        && (!candidate.binding_matches(&binding) || !candidate.revision_matches(&revision))
    {
        return Err(do_not_retry(
            "Verification inputs changed while a command outcome was unresolved",
        ));
    }
    if validate_report(&candidate.report, &state.ticket_text).is_err() {
        if candidate_requires_fail_closed(&candidate, explicit_resume_pending) {
            return Err(do_not_retry(
                "Accepted verification report changed while a command outcome was unresolved",
            ));
        }
        AcceptedCandidate::clear(dir)?;
        return Ok(false);
    }
    if state.manager_repair_context.as_ref().is_some_and(|repair| {
        super::attempts::verify::validate_batch_work_evidence(
            &candidate.report,
            repair,
            latest_direction,
            latest_decision_uid,
        )
        .is_err()
    }) {
        if candidate_requires_fail_closed(&candidate, explicit_resume_pending) {
            return Err(do_not_retry(
                "Accepted multi-finding code-review report lacks per-work-item acceptance evidence while verification outcome is unresolved",
            ));
        }
        AcceptedCandidate::clear(dir)?;
        return Ok(false);
    }
    if force_author_correction
        && state.manager_repair_context.is_none()
        && super::attempts::verify::validate_direction_checklist_evidence(
            &candidate.report,
            latest_direction,
            latest_decision_uid,
        )
        .is_err()
    {
        if candidate_requires_fail_closed(&candidate, explicit_resume_pending) {
            return Err(do_not_retry(
                "Accepted author-correction report lacks exact evidence for the latest direction checklist while verification outcome is unresolved",
            ));
        }
        AcceptedCandidate::clear(dir)?;
        return Ok(false);
    }
    let opt_in_new_tests = if let Some(repair) = state.manager_repair_context.as_ref() {
        match super::attempts::new_rust_test_gate::validate_before_checks(
            &candidate.report,
            repair,
            latest_direction,
            latest_decision_uid,
            &state.task_repository,
            runner,
        ) {
            Ok(citations) => citations,
            Err(error) => {
                let detail = format!("{error:#}");
                if candidate_requires_fail_closed(&candidate, explicit_resume_pending) {
                    return Err(do_not_retry(format!(
                        "Accepted opt-in new Rust test evidence failed while verification outcome was unresolved. {detail}"
                    )));
                }
                state.detail = detail;
                save(dir, state)?;
                AcceptedCandidate::clear(dir)?;
                return Ok(false);
            }
        }
    } else {
        None
    };
    let task_gates = initial_reconciliation::support::required_task_checks_at_commit(
        &state.task_repository,
        runner,
        &state.base_commit,
    )?;
    let plan =
        match super::super::plan_commands(dir, &candidate.report.verification, &task_gates, &[]) {
            Ok(plan) if plan.commands == candidate.commands => plan,
            _ => {
                if candidate_requires_fail_closed(&candidate, explicit_resume_pending) {
                    return Err(do_not_retry(
                        "Verification plan changed while a command outcome was unresolved",
                    ));
                }
                AcceptedCandidate::clear(dir)?;
                return Ok(false);
            }
        };
    let explicit_deadline_resume =
        consume_explicit_resume_for_state(&mut candidate, dir, &plan.application_owned, state)?;
    if explicit_resume_pending
        && explicit_deadline_resume
        && let Some(detail) = explicit_resume::terminal_failure_feedback(dir, state)?
    {
        explicit_resume::mark_cleanup_started(dir)?;
        state.detail = detail;
        save(dir, state)?;
        AcceptedCandidate::clear(dir)?;
        explicit_resume::clear_intent(dir)?;
        return Ok(false);
    }
    anyhow::ensure!(
        !explicit_deadline_resume_pending(dir)?,
        "Explicit deadline resume intent remained after terminal failure reconciliation"
    );
    state.status = ImplementationStatus::Verifying;
    save(dir, state)?;
    initial_reconciliation::support::generated::quarantine_untrusted_ignored(runner, state, dir)?;
    let stamp = chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default();
    let mut evidence = Vec::new();
    match super::checks::run(super::checks::Run {
        runner,
        activity_root,
        state,
        dir,
        plan: &plan,
        stamp,
        evidence: &mut evidence,
        candidate: &mut candidate,
    }) {
        Ok(Some(_failure)) if explicit_deadline_resume => {
            return Err(do_not_retry(
                "Explicit verification recovery failed a gate; implementation was not replayed",
            ));
        }
        Ok(Some(_failure)) => {
            if candidate.has_unresolved_marker() {
                return Err(do_not_retry(
                    "A verification command failed while a later command outcome remained unresolved",
                ));
            }
            AcceptedCandidate::clear(dir)?;
            return Ok(false);
        }
        Ok(None) => {}
        Err(error)
            if error
                .downcast_ref::<crate::core::implementation::runner::VerificationOutcomeUnknown>()
                .is_some() =>
        {
            return Err(do_not_retry(format!(
                "Verification outcome unknown; no command or implementer was replayed. {error}"
            )));
        }
        Err(error)
            if error
                .downcast_ref::<crate::core::implementation::runner::VerificationReceiptStale>()
                .is_some() =>
        {
            return Err(do_not_retry(format!(
                "Verification checkpoint is stale while its outcome may be unresolved. {error}"
            )));
        }
        Err(error) if error.downcast_ref::<AcceptedInputStale>().is_some() => {
            return Err(do_not_retry(format!(
                "Verification inputs changed while its outcome may be unresolved. {error}"
            )));
        }
        Err(error) => return Err(error),
    }
    let verified_tests = match super::attempts::new_rust_test_gate::validate_after_checks(
        opt_in_new_tests.as_deref(),
        &evidence,
    ) {
        Ok(bindings) => bindings,
        Err(error) => {
            let detail = format!("{error:#}");
            if candidate_requires_fail_closed(&candidate, explicit_resume_pending) {
                return Err(do_not_retry(format!(
                    "Accepted opt-in new Rust test evidence failed while verification outcome was unresolved. {detail}"
                )));
            }
            state.detail = detail;
            save(dir, state)?;
            AcceptedCandidate::clear(dir)?;
            return Ok(false);
        }
    };
    ensure_same_head(runner, state, expected_head)?;
    if let Err(error) = runner.git(&state.task_repository, &["diff", "--check"]) {
        AcceptedCandidate::clear(dir)?;
        return Err(error);
    }
    candidate.report.verification = plan.commands;
    super::attempts::new_rust_test_gate::attach_verified_commands(
        &mut candidate.report,
        verified_tests.as_deref(),
    )?;
    let qa_correction_author = if let Some(planning_store) = planning_store
        && let Some(task_uid) = state.task_uid.as_deref()
        && let Some(task) = crate::core::lifecycle::LifecycleStore::new(planning_store)
            .task_for_planning_item(task_uid)?
        && task.phase == crate::core::lifecycle::TaskPhase::Running
        && task.has_active_qa_correction()
    {
        let author = candidate.qa_correction_author.as_ref().ok_or_else(|| {
            anyhow::anyhow!(
                "Accepted QA correction candidate has no persisted implementation author identity"
            )
        })?;
        Some(crate::harness::ReviewExecutionIdentity {
            execution_id: author.execution_id.clone(),
            session_id: author.session_id.clone(),
            runtime_qa_screenshot_review: None,
        })
    } else {
        None
    };
    let corrective_author =
        corrective_author::candidate_author_if_required(planning_store, state, &candidate)?;
    let result = super::super::commit::finalize_verified(
        planning_store,
        dir,
        state,
        runner,
        candidate.report,
        super::super::commit::VerifiedCommitBinding {
            head: expected_head,
            correction_baseline,
            qa_correction_author: qa_correction_author.as_ref(),
            corrective_author: corrective_author.as_ref(),
        },
    );
    AcceptedCandidate::clear(dir)?;
    result?;
    Ok(true)
}

fn load_for_dispatch(
    dir: &Path,
    state: &mut Implementation,
    expected_binding: &str,
    expected_revision: &str,
) -> anyhow::Result<Option<AcceptedCandidate>> {
    let path = dir.join(candidate::CANDIDATE_NAME);
    match std::fs::symlink_metadata(&path) {
        Ok(_) => AcceptedCandidate::load(dir, expected_binding, expected_revision),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            if explicit_deadline_resume_pending(dir)? {
                anyhow::ensure!(
                    explicit_resume::cleanup_started(dir)?,
                    "Accepted verification report disappeared before validated cleanup"
                );
                reconcile_orphaned_terminal_failure(dir, state)?;
                anyhow::ensure!(
                    !explicit_deadline_resume_pending(dir)?,
                    "Accepted verification report disappeared without a proven terminal failure"
                );
            }
            Ok(None)
        }
        Err(error) => Err(error.into()),
    }
}

fn reconcile_orphaned_terminal_failure(
    dir: &Path,
    state: &mut Implementation,
) -> anyhow::Result<()> {
    if explicit_deadline_resume_pending(dir)?
        && let Some(detail) = explicit_resume::terminal_failure_feedback(dir, state)?
    {
        state.detail = detail;
        save(dir, state)?;
        explicit_resume::clear_intent(dir)?;
    }
    Ok(())
}

fn candidate_requires_fail_closed(
    candidate: &AcceptedCandidate,
    explicit_resume_pending: bool,
) -> bool {
    candidate.has_unresolved_marker() || explicit_resume_pending
}

fn do_not_retry(message: impl Into<String>) -> anyhow::Error {
    anyhow::Error::new(status::FailureCause(Failure::new(
        FailureKind::Verification,
        RecoveryDisposition::DoNotRetry,
        message.into(),
    )))
}

fn ensure_same_head(
    runner: &Runner,
    state: &Implementation,
    expected_head: &str,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        runner.git(&state.task_repository, &["symbolic-ref", "--short", "HEAD"])? == state.branch,
        "Implementation changed branches; refusing to publish"
    );
    anyhow::ensure!(
        runner.git(&state.task_repository, &["rev-parse", "HEAD"])? == expected_head,
        "Implementation changed commit history; refusing to publish"
    );
    Ok(())
}

pub(super) fn binding(
    runner: &Runner,
    dir: &Path,
    state: &Implementation,
    approved_reference: Option<&str>,
    user_context: Option<&str>,
    latest_decision_uid: Option<&str>,
) -> anyhow::Result<(String, String)> {
    binding::fingerprint(
        runner,
        dir,
        state,
        approved_reference,
        user_context,
        latest_decision_uid,
    )
}

pub(super) fn accepted_qa_correction_author_identity(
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
    if task.phase != crate::core::lifecycle::TaskPhase::Running || !task.has_active_qa_correction()
    {
        return Ok(None);
    }
    let approved_reference =
        super::super::approved_reference::for_task(Some(planning_store), state)?;
    let (expected_binding, expected_revision) = binding(
        runner,
        dir,
        state,
        approved_reference.as_deref(),
        user_context,
        latest_decision_uid,
    )?;
    let candidate = AcceptedCandidate::load(dir, &expected_binding, &expected_revision)?
        .ok_or_else(|| anyhow::anyhow!("Accepted QA correction candidate disappeared"))?;
    let author = candidate.qa_correction_author.ok_or_else(|| {
        anyhow::anyhow!(
            "Accepted QA correction candidate has no persisted implementation author identity"
        )
    })?;
    Ok(Some(crate::harness::ReviewExecutionIdentity {
        execution_id: author.execution_id,
        session_id: author.session_id,
        runtime_qa_screenshot_review: None,
    }))
}

#[cfg(test)]
#[path = "recovery/explicit_resume_tests.rs"]
mod explicit_resume_tests;
#[cfg(test)]
#[path = "recovery_tests.rs"]
mod tests;
