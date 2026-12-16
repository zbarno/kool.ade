use super::*;

pub(super) fn confirmed_app_owned_gates(
    dir: &Path,
    state: &Implementation,
    runner: &Runner,
) -> Vec<crate::harness::AppOwnedFullSuiteGate> {
    initial_reconciliation::support::required_task_checks_at_commit(
        &state.task_repository,
        runner,
        &state.base_commit,
    )
    .ok()
    .and_then(|task_gates| {
        super::super::super::confirmed_app_owned_commands(dir, &task_gates, &[]).ok()
    })
    .unwrap_or_default()
    .into_iter()
    .filter_map(|command| crate::harness::AppOwnedFullSuiteGate::from_command(&command))
    .collect()
}
