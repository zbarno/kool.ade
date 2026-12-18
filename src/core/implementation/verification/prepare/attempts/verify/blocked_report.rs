use super::*;

#[allow(clippy::too_many_arguments)]
pub(super) fn failed_report(
    mut detail: String,
    verification_failure: bool,
    checklist_evidence_rejection: bool,
    report: &Report,
    state: &Implementation,
    repair_lifecycle_task_uid: Option<&str>,
    direction: Option<&crate::core::planning_work::TaskDecisionRecordV1>,
    latest_decision_uid: Option<&str>,
    repo: &Path,
    runner: &Runner,
) -> ReportCheckResult {
    if let Some(diagnostic) = new_rust_tests::blocked_report_diagnostic(
        report,
        state.manager_repair_context.as_ref(),
        repair_lifecycle_task_uid,
        direction,
        latest_decision_uid,
        repo,
        runner,
    ) {
        detail.push_str("\n\n");
        detail.push_str(&diagnostic);
    }
    ReportCheckResult::Failed {
        detail,
        verification_failure,
        checklist_evidence_rejection,
    }
}
