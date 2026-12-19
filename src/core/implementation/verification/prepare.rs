use super::*;
mod attempts;
pub(in crate::core::implementation) use attempts::verify::is_direct_test_forwarder;
pub(in crate::core::implementation) use attempts::verify::validate_direction_checklist_evidence;
mod checks;
mod recovery;

pub(super) fn clear_known_test_failure(dir: &Path) {
    recovery::clear_for_explicit_retry(dir);
}

pub(in crate::core::implementation) fn arm_explicit_deadline_resume(
    dir: &Path,
) -> anyhow::Result<bool> {
    recovery::arm_explicit_deadline_resume(dir)
}

pub(in crate::core::implementation) fn arm_explicit_local_verification_resume(
    dir: &Path,
    state: &Implementation,
) -> anyhow::Result<bool> {
    recovery::arm_explicit_local_verification_resume(dir, state)
}

#[allow(clippy::too_many_arguments)] // These are run-scoped policies passed through verification.
pub(in crate::core::implementation) fn prepare_verified(
    planning_store: Option<&crate::artifacts::planning_store::PlanningStore>,
    repo: &Path,
    activity_root: Option<&Path>,
    dir: &Path,
    state: &mut Implementation,
    harness: &dyn AiHarness,
    runner: &Runner,
    user_context: Option<&str>,
    latest_decision_uid: Option<&str>,
    validated_direction: Option<&crate::core::planning_work::TaskDecisionRecordV1>,
    accrual: Option<&crate::core::time_accrual::AgentSpan>,
    computer_use: Option<&crate::core::implementation::ComputerUseRunContext>,
    force_author_correction: bool,
    protect_verified_artifacts: bool,
    require_existing_verification: bool,
) -> anyhow::Result<()> {
    let (clean, head) = workspace::prepare_workspace(repo, dir, state, runner)?;
    let already_verified =
        !force_author_correction && requirements::already_verified(dir, state, clean, &head)?;
    enforce_existing_verification(require_existing_verification, already_verified)?;
    let review_refresh_resume = crate::core::implementation::load_code_review_refresh_for_state(
        dir,
        state.verified_head.as_deref(),
    )?
    .is_some();
    enforce_review_refresh_verified(review_refresh_resume, already_verified)?;
    if already_verified {
        recovery::AcceptedCandidate::clear(dir)?;
    }
    if already_verified && state.pr_url.is_some() {
        return Ok(());
    }
    if !already_verified {
        let correction_baseline = protect_verified_artifacts
            .then(|| state.verified_head.clone())
            .flatten();
        if recovery::resume_if_present(
            planning_store,
            activity_root,
            dir,
            state,
            runner,
            user_context,
            latest_decision_uid,
            validated_direction,
            force_author_correction,
            &head,
            correction_baseline.as_deref(),
        )? {
            return Ok(());
        }
        let report = attempts::run(
            planning_store,
            activity_root,
            dir,
            state,
            harness,
            runner,
            user_context,
            latest_decision_uid,
            validated_direction,
            accrual,
            computer_use,
            force_author_correction,
        )?;
        let qa_correction_author = recovery::accepted_qa_correction_author_identity(
            planning_store,
            dir,
            state,
            runner,
            user_context,
            latest_decision_uid,
        )?;
        let corrective_author = recovery::accepted_corrective_author_identity(
            planning_store,
            dir,
            state,
            runner,
            user_context,
            latest_decision_uid,
        )?;
        let result = commit::finalize_verified(
            planning_store,
            dir,
            state,
            runner,
            report,
            commit::VerifiedCommitBinding {
                head: &head,
                correction_baseline: correction_baseline.as_deref(),
                qa_correction_author: qa_correction_author.as_ref(),
                corrective_author: corrective_author.as_ref(),
            },
        );
        recovery::AcceptedCandidate::clear(dir)?;
        return result;
    }
    Ok(())
}

fn enforce_review_refresh_verified(
    review_refresh_resume: bool,
    already_verified: bool,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        !review_refresh_resume || already_verified,
        "The saved verified code-review subject changed before reviewer-proof refresh. Automatic recovery stopped before implementation or verification; inspect the task and explicitly Resume it."
    );
    Ok(())
}

fn enforce_existing_verification(
    require_existing_verification: bool,
    already_verified: bool,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        !require_existing_verification || already_verified,
        "QA reviewer recovery requires the same clean, previously verified correction candidate; author dispatch is blocked"
    );
    Ok(())
}

#[cfg(test)]
#[path = "prepare/review_refresh_tests.rs"]
mod review_refresh_tests;
