use super::*;
mod attempts;
mod checks;
mod recovery;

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
    accrual: Option<&crate::core::time_accrual::AgentSpan>,
    computer_use: Option<&crate::core::implementation::ComputerUseRunContext>,
) -> anyhow::Result<()> {
    let (clean, head) = workspace::prepare_workspace(repo, dir, state, runner)?;
    let already_verified = requirements::already_verified(dir, state, clean, &head)?;
    if already_verified {
        recovery::AcceptedCandidate::clear(dir)?;
    }
    if already_verified && state.pr_url.is_some() {
        return Ok(());
    }
    if !already_verified {
        if recovery::resume_if_present(
            planning_store,
            activity_root,
            dir,
            state,
            runner,
            user_context,
            latest_decision_uid,
            &head,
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
            accrual,
            computer_use,
        )?;
        let result = commit::finalize_verified(planning_store, dir, state, runner, report, &head);
        recovery::AcceptedCandidate::clear(dir)?;
        return result;
    }
    Ok(())
}
