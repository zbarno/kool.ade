use super::{BlockerDisposition, Observation, Report, ReportStatus, Tracker};
use std::path::Path;

pub(in crate::core::implementation::verification::prepare::attempts) fn observe_report_with_focused_deferral(
    tracker: &mut Tracker,
    runner: &crate::core::implementation::runner::Runner,
    directory: &Path,
    repository: &Path,
    report: Option<&Report>,
    stage_out_failure: Option<
        crate::harness::execution_security::ImplementationStageOutArchiveFailure,
    >,
    focused_deferral: Option<[u8; 32]>,
) -> anyhow::Result<Observation> {
    let Some(report) = report.filter(|report| {
        report.status == ReportStatus::Blocked
            && report.blocker_disposition == BlockerDisposition::MachineRepair
    }) else {
        tracker.reset()?;
        return Ok(Observation::default());
    };
    let fingerprint =
        super::super::super::checkpoint::workspace_revision(runner, directory, repository)?;
    tracker.observe_with_signals(&fingerprint, report, stage_out_failure, focused_deferral)
}
