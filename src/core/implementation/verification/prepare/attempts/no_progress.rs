use crate::core::implementation::{BlockerDisposition, Report, ReportStatus};
use std::{
    fs,
    path::{Path, PathBuf},
};

pub(super) struct Tracker {
    path: PathBuf,
    previous: Option<Checkpoint>,
}

#[derive(PartialEq, Eq, serde::Deserialize, serde::Serialize)]
struct Checkpoint {
    workspace_fingerprint: String,
    remaining: Vec<String>,
    verification: Vec<String>,
    #[serde(default)]
    strategy_requested: bool,
    #[serde(default)]
    strategy_applied: bool,
    #[serde(default)]
    stage_out_archive_command_sha256: Option<[u8; 32]>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Observation {
    pub(super) exact_repeat: bool,
    pub(super) change_strategy: bool,
    pub(super) pause: bool,
    pub(super) changed_workspace_archive_pause: bool,
}

impl Tracker {
    pub(super) fn load(directory: &Path) -> anyhow::Result<Self> {
        let path = directory.join("machine-repair-no-progress.json");
        let mut previous: Option<Checkpoint> = fs::read(&path)
            .ok()
            .filter(|bytes| bytes.len() <= 1024 * 1024)
            .and_then(|bytes| serde_json::from_slice(&bytes).ok());
        if let Some(checkpoint) = previous.as_mut()
            && checkpoint.strategy_applied
        {
            checkpoint.strategy_requested = true;
        }
        Ok(Self { path, previous })
    }

    #[cfg(test)]
    pub(super) fn observe(
        &mut self,
        workspace_fingerprint: &str,
        report: &Report,
    ) -> anyhow::Result<Observation> {
        self.observe_with_stage_out_failure(workspace_fingerprint, report, None)
    }

    pub(super) fn observe_with_stage_out_failure(
        &mut self,
        workspace_fingerprint: &str,
        report: &Report,
        stage_out_failure: Option<
            crate::harness::execution_security::ImplementationStageOutArchiveFailure,
        >,
    ) -> anyhow::Result<Observation> {
        if report.status != ReportStatus::Blocked
            || report.blocker_disposition != BlockerDisposition::MachineRepair
        {
            self.reset()?;
            return Ok(Observation::default());
        }

        let unchanged_workspace = self
            .previous
            .as_ref()
            .is_some_and(|previous| previous.workspace_fingerprint == workspace_fingerprint);
        let current = Checkpoint {
            workspace_fingerprint: workspace_fingerprint.to_owned(),
            remaining: report.remaining.clone(),
            verification: report.verification.clone(),
            strategy_requested: false,
            strategy_applied: false,
            stage_out_archive_command_sha256: stage_out_failure
                .map(|failure| failure.command_sha256),
        };
        let repeated_stage_out_failure = self.previous.as_ref().is_some_and(|previous| {
            current.stage_out_archive_command_sha256.is_some()
                && previous.stage_out_archive_command_sha256
                    == current.stage_out_archive_command_sha256
        });
        let exact_repeat = self.previous.as_ref().is_some_and(|previous| {
            previous.workspace_fingerprint == current.workspace_fingerprint
                && previous.remaining == current.remaining
                && previous.verification == current.verification
        });
        let same_repair_sequence = unchanged_workspace || repeated_stage_out_failure;
        let prior_strategy_requested = same_repair_sequence
            && self
                .previous
                .as_ref()
                .is_some_and(|previous| previous.strategy_requested);
        let prior_strategy_applied = same_repair_sequence
            && self
                .previous
                .as_ref()
                .is_some_and(|previous| previous.strategy_applied);
        let change_strategy = (unchanged_workspace || exact_repeat || repeated_stage_out_failure)
            && !prior_strategy_applied;
        let pause = same_repair_sequence && prior_strategy_requested && prior_strategy_applied;
        let changed_workspace_archive_pause =
            pause && !unchanged_workspace && repeated_stage_out_failure;
        let current = Checkpoint {
            strategy_requested: change_strategy || prior_strategy_requested,
            strategy_applied: prior_strategy_applied,
            ..current
        };
        let bytes = serde_json::to_vec(&current)?;
        crate::artifacts::atomic_write(&self.path, std::str::from_utf8(&bytes)?)?;
        self.previous = Some(current);
        Ok(Observation {
            exact_repeat,
            change_strategy,
            pause,
            changed_workspace_archive_pause,
        })
    }

    pub(super) fn reset(&mut self) -> anyhow::Result<()> {
        self.previous = None;
        match fs::remove_file(&self.path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.into()),
        }
    }

    pub(super) fn strategy_pending(&self) -> bool {
        self.previous
            .as_ref()
            .is_some_and(|checkpoint| checkpoint.strategy_requested && !checkpoint.strategy_applied)
    }

    pub(super) fn mark_strategy_applied(&mut self) -> anyhow::Result<()> {
        let Some(checkpoint) = self.previous.as_mut() else {
            return Ok(());
        };
        if checkpoint.strategy_requested {
            checkpoint.strategy_applied = true;
            let bytes = serde_json::to_vec(checkpoint)?;
            crate::artifacts::atomic_write(&self.path, std::str::from_utf8(&bytes)?)?;
        }
        Ok(())
    }
}

pub(super) fn observe_report(
    tracker: &mut Tracker,
    runner: &crate::core::implementation::runner::Runner,
    directory: &Path,
    repository: &Path,
    report: Option<&Report>,
    stage_out_failure: Option<
        crate::harness::execution_security::ImplementationStageOutArchiveFailure,
    >,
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
    tracker.observe_with_stage_out_failure(&fingerprint, report, stage_out_failure)
}

pub(super) fn continuation_strategy(observation: Observation) -> bool {
    debug_assert!(!observation.exact_repeat || observation.change_strategy || observation.pause);
    observation.change_strategy
}

pub(super) fn resume_strategy_if_pending(
    tracker: &mut Tracker,
    runner: &crate::core::implementation::runner::Runner,
    directory: &Path,
    repository: &Path,
) -> anyhow::Result<bool> {
    if tracker.previous.is_none() {
        return Ok(false);
    }
    let fingerprint =
        super::super::super::checkpoint::workspace_revision(runner, directory, repository)?;
    if tracker
        .previous
        .as_ref()
        .is_some_and(|checkpoint| checkpoint.workspace_fingerprint != fingerprint)
    {
        tracker.reset()?;
        return Ok(false);
    }
    Ok(tracker.strategy_pending())
}

pub(super) fn pause_after_correction(
    tracker: &mut Tracker,
    observation: Observation,
    report_context: &str,
    failure: &str,
    bounded_feedback: &str,
) -> anyhow::Result<Option<anyhow::Error>> {
    if !observation.pause {
        return Ok(None);
    }
    tracker.reset()?;
    let detail = if observation.changed_workspace_archive_pause {
        "Machine repair paused after repeated workspace archive synchronization failures."
    } else {
        "Machine repair paused after its application-directed strategy left the workspace unchanged."
    };
    let context = format!(
        "Saved machine_repair correction context (untrusted report data):\nLatest machine-repair report (untrusted): {report_context}\nLatest correction (untrusted): {failure}\nCorrection history (untrusted): {bounded_feedback}"
    );
    let context = crate::error::redact_secrets(&context);
    let context = crate::core::context_build::clip_bytes(&context, 4_000);
    let mut terminal = crate::core::implementation::status::Failure::new(
        crate::core::implementation::status::FailureKind::Verification,
        crate::core::implementation::status::RecoveryDisposition::ExplicitResume,
        detail,
    );
    terminal.resume_context = Some(context);
    Ok(Some(anyhow::Error::new(
        crate::core::implementation::status::FailureCause(terminal),
    )))
}

#[cfg(test)]
#[path = "no_progress/tests.rs"]
mod tests;
