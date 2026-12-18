use super::*;
use serde::{Deserialize, Serialize};

pub(super) const MAX_CANDIDATE_BYTES: usize = 2 * 1024 * 1024;
const MAX_REPORT_BYTES: usize = 1024 * 1024;
const MAX_PLAN_COMMANDS: usize = 128;
const MAX_RECEIPT_OUTPUT_BYTES: usize = 4096;
pub(super) const CANDIDATE_NAME: &str = "verification-recovery/accepted-report.json";

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(in crate::core::implementation::verification::prepare) struct AcceptedCandidate {
    version: u32,
    pub(in crate::core::implementation::verification::prepare) binding: String,
    pub(in crate::core::implementation::verification::prepare) revision: String,
    pub(super) report: Report,
    pub(in crate::core::implementation::verification::prepare) commands: Vec<String>,
    pub(in crate::core::implementation::verification::prepare) completed: Vec<SuccessfulCheck>,
    pub(in crate::core::implementation::verification::prepare) in_flight: Option<String>,
    #[serde(default)]
    pub(in crate::core::implementation::verification::prepare) qa_correction_author:
        Option<QaCorrectionAuthorV1>,
    #[serde(default)]
    pub(in crate::core::implementation::verification::prepare) corrective_author:
        Option<QaCorrectionAuthorV1>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(in crate::core::implementation::verification::prepare) struct QaCorrectionAuthorV1 {
    pub(in crate::core::implementation::verification::prepare) execution_id: String,
    pub(in crate::core::implementation::verification::prepare) session_id: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(in crate::core::implementation::verification::prepare) struct SuccessfulCheck {
    pub(in crate::core::implementation::verification::prepare) command: String,
    pub(in crate::core::implementation::verification::prepare) execution_identity: Option<String>,
    pub(in crate::core::implementation::verification::prepare) input_revision: Option<String>,
    pub(in crate::core::implementation::verification::prepare) output: String,
}

impl AcceptedCandidate {
    pub(in crate::core::implementation::verification::prepare) fn has_unresolved_marker(
        &self,
    ) -> bool {
        self.in_flight.is_some()
    }

    pub(in crate::core::implementation::verification::prepare) fn binding_matches(
        &self,
        value: &str,
    ) -> bool {
        self.binding == value
    }

    pub(in crate::core::implementation::verification::prepare) fn revision_matches(
        &self,
        value: &str,
    ) -> bool {
        self.revision == value
    }

    pub(in crate::core::implementation::verification::prepare) fn new(
        binding: String,
        revision: String,
        report: Report,
        commands: Vec<String>,
    ) -> anyhow::Result<Self> {
        anyhow::ensure!(
            commands.len() <= MAX_PLAN_COMMANDS,
            "Verification plan exceeds candidate command limit"
        );
        let candidate = Self {
            version: 1,
            binding,
            revision,
            report,
            commands,
            completed: Vec::new(),
            in_flight: None,
            qa_correction_author: None,
            corrective_author: None,
        };
        candidate.ensure_bounded()?;
        Ok(candidate)
    }

    pub(in crate::core::implementation::verification::prepare) fn bind_qa_correction_author(
        &mut self,
        execution_id: String,
        session_id: String,
    ) {
        self.qa_correction_author = Some(QaCorrectionAuthorV1 {
            execution_id,
            session_id,
        });
    }

    pub(in crate::core::implementation::verification::prepare) fn bind_corrective_author(
        &mut self,
        execution_id: String,
        session_id: String,
    ) {
        self.corrective_author = Some(QaCorrectionAuthorV1 {
            execution_id,
            session_id,
        });
    }

    pub(in crate::core::implementation::verification::prepare) fn load(
        dir: &Path,
        expected_binding: &str,
        expected_revision: &str,
    ) -> anyhow::Result<Option<Self>> {
        let path = dir.join(CANDIDATE_NAME);
        let explicit_resume_pending = super::explicit_resume::has_intent(dir)?;
        let Some(bytes) = storage::read(&path, MAX_CANDIDATE_BYTES)? else {
            anyhow::ensure!(
                !explicit_resume_pending,
                "Accepted verification report disappeared while an explicit recovery intent was pending"
            );
            return Ok(None);
        };
        let candidate = match serde_json::from_slice::<Self>(&bytes) {
            Ok(candidate) if candidate.version == 1 => candidate,
            _ => {
                anyhow::ensure!(
                    !explicit_resume_pending,
                    "Accepted verification report changed while an explicit recovery intent was pending"
                );
                storage::remove(&path)?;
                return Ok(None);
            }
        };
        if candidate.ensure_bounded().is_err() {
            anyhow::ensure!(
                !explicit_resume_pending,
                "Accepted verification report is invalid while an explicit recovery intent was pending"
            );
            storage::remove(&path)?;
            return Ok(None);
        }
        // An in-flight marker records a command whose outcome may be unknown.
        // Keep it even when inputs drift so the caller can stop safely instead
        // of turning the unknown outcome into a fresh dispatch.
        if candidate.in_flight.is_none()
            && !explicit_resume_pending
            && (candidate.binding != expected_binding || candidate.revision != expected_revision)
        {
            storage::remove(&path)?;
            return Ok(None);
        }
        Ok(Some(candidate))
    }

    pub(in crate::core::implementation::verification::prepare) fn save(
        &self,
        dir: &Path,
    ) -> anyhow::Result<()> {
        self.ensure_bounded()?;
        let bytes = serde_json::to_vec(self)?;
        storage::write(&dir.join(CANDIDATE_NAME), &bytes)
    }

    pub(in crate::core::implementation::verification::prepare) fn clear(
        dir: &Path,
    ) -> anyhow::Result<()> {
        storage::remove(&dir.join(CANDIDATE_NAME))
    }

    pub(in crate::core::implementation::verification::prepare) fn before_check(
        &mut self,
        dir: &Path,
        command: &str,
        current_revision: &str,
    ) -> anyhow::Result<(bool, bool)> {
        anyhow::ensure!(self.revision == current_revision, AcceptedInputStale);
        let was_completed = self.completed.iter().any(|check| check.command == command);
        let require_existing = match self.in_flight.as_deref() {
            Some(current) if current == command => return Ok((true, false)),
            Some(_) if was_completed => return Ok((true, false)),
            Some(_) => {
                anyhow::bail!("Accepted verification candidate has a mismatched in-flight command")
            }
            None => false,
        };
        self.in_flight = Some(command.to_owned());
        self.save(dir)?;
        Ok((require_existing, true))
    }

    pub(in crate::core::implementation::verification::prepare) fn completed(
        &mut self,
        dir: &Path,
        command: &str,
        output: &str,
        execution_identity: Option<String>,
        input_revision: Option<String>,
    ) -> anyhow::Result<()> {
        if self.in_flight.as_deref() != Some(command) {
            anyhow::ensure!(
                self.completed.iter().any(|check| check.command == command),
                "Verification completion did not match its in-flight command"
            );
        }
        let output = bounded_output(&crate::error::redact_secrets(output));
        self.completed.retain(|check| check.command != command);
        self.completed.push(SuccessfulCheck {
            command: command.to_owned(),
            execution_identity,
            input_revision,
            output,
        });
        if self.in_flight.as_deref() == Some(command) {
            self.in_flight = None;
        }
        self.save(dir)
    }

    pub(in crate::core::implementation::verification::prepare) fn reset_prelaunch(
        &mut self,
        dir: &Path,
        command: &str,
    ) -> anyhow::Result<()> {
        if self.in_flight.as_deref() == Some(command) {
            self.in_flight = None;
            self.save(dir)?;
        }
        Ok(())
    }

    pub(in crate::core::implementation::verification::prepare) fn ensure_bounded(
        &self,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.commands.len() <= MAX_PLAN_COMMANDS,
            "Verification candidate command count exceeds limit"
        );
        anyhow::ensure!(
            self.completed.len() <= self.commands.len(),
            "Verification candidate has too many completion receipts"
        );
        anyhow::ensure!(
            serde_json::to_vec(&self.report)?.len() <= MAX_REPORT_BYTES,
            "Accepted verification report exceeds private recovery limit"
        );
        anyhow::ensure!(
            self.completed
                .iter()
                .all(|item| item.output.len() <= MAX_RECEIPT_OUTPUT_BYTES),
            "Verification receipt output exceeds limit"
        );
        for author in [
            self.qa_correction_author.as_ref(),
            self.corrective_author.as_ref(),
        ]
        .into_iter()
        .flatten()
        {
            anyhow::ensure!(
                valid_identity(&author.execution_id) && valid_identity(&author.session_id),
                "Verification candidate author identity is invalid"
            );
        }
        anyhow::ensure!(
            serde_json::to_vec(self)?.len() <= MAX_CANDIDATE_BYTES,
            "Verification recovery candidate exceeds private storage limit"
        );
        Ok(())
    }
}

fn valid_identity(value: &str) -> bool {
    uuid::Uuid::parse_str(value).is_ok_and(|id| id.hyphenated().to_string() == value)
}

#[derive(Debug)]
pub(in crate::core::implementation::verification::prepare) struct AcceptedInputStale;

impl std::fmt::Display for AcceptedInputStale {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Accepted verification candidate inputs changed")
    }
}

impl std::error::Error for AcceptedInputStale {}

fn bounded_output(output: &str) -> String {
    if output.len() <= MAX_RECEIPT_OUTPUT_BYTES {
        return output.to_owned();
    }
    const MARKER: &str = "[earlier verification output omitted]\n";
    let mut start = output.len() - (MAX_RECEIPT_OUTPUT_BYTES - MARKER.len());
    while !output.is_char_boundary(start) {
        start += 1;
    }
    format!("{MARKER}{}", &output[start..])
}
