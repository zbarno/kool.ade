use super::{AcceptedCandidate, candidate, storage};
use serde::{Deserialize, Serialize};
use sha2::Digest;
use std::{collections::BTreeSet, path::Path};

pub(super) const EXPLICIT_RESUME_NAME: &str = "verification-recovery/explicit-deadline-resume.json";

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ExplicitDeadlineResume {
    version: u32,
    explicit_operator_approval: bool,
    candidate_sha256: String,
    consumed_candidate_sha256: String,
    command: String,
}

pub(in crate::core::implementation) fn arm_explicit_deadline_resume(
    dir: &Path,
) -> anyhow::Result<bool> {
    let path = dir.join(candidate::CANDIDATE_NAME);
    let Some(bytes) = storage::read(&path, candidate::MAX_CANDIDATE_BYTES)? else {
        return Ok(false);
    };
    let Ok(candidate) = serde_json::from_slice::<AcceptedCandidate>(&bytes) else {
        return Ok(false);
    };
    if candidate.ensure_bounded().is_err() {
        return Ok(false);
    }
    let Some(command) = candidate.in_flight.as_deref() else {
        return Ok(false);
    };
    if !safe_verification_command(command)
        || !candidate
            .commands
            .iter()
            .all(|planned| safe_verification_command(planned))
        || !candidate.completed.iter().all(|check| {
            safe_verification_command(&check.command) && candidate.commands.contains(&check.command)
        })
        || !candidate.commands.iter().any(|planned| planned == command)
        || candidate
            .completed
            .iter()
            .any(|check| check.command == command)
    {
        return Ok(false);
    }
    let intent_path = dir.join(EXPLICIT_RESUME_NAME);
    if let Some(existing_bytes) = storage::read(&intent_path, 4096)? {
        let existing: ExplicitDeadlineResume = serde_json::from_slice(&existing_bytes)?;
        anyhow::ensure!(
            existing.version == 1 && existing.explicit_operator_approval,
            "Explicit verification recovery lacks a valid operator approval intent"
        );
        anyhow::ensure!(
            existing.candidate_sha256 == sha256(&bytes) && existing.command == command,
            "A pending explicit verification recovery intent is stale"
        );
        return Ok(true);
    }
    let mut consumed = candidate.clone();
    consumed.in_flight = None;
    let consumed_bytes = serde_json::to_vec(&consumed)?;
    let intent = ExplicitDeadlineResume {
        version: 1,
        explicit_operator_approval: true,
        candidate_sha256: sha256(&bytes),
        consumed_candidate_sha256: sha256(&consumed_bytes),
        command: command.to_owned(),
    };
    storage::write(&intent_path, &serde_json::to_vec(&intent)?)?;
    Ok(true)
}

pub(in crate::core::implementation::verification::prepare) fn consume_explicit_deadline_resume(
    candidate: &mut AcceptedCandidate,
    dir: &Path,
    application_owned: &BTreeSet<String>,
) -> anyhow::Result<bool> {
    let intent_path = dir.join(EXPLICIT_RESUME_NAME);
    let Some(intent_bytes) = storage::read(&intent_path, 4096)? else {
        return Ok(false);
    };
    let intent: ExplicitDeadlineResume = serde_json::from_slice(&intent_bytes)?;
    anyhow::ensure!(
        intent.version == 1 && intent.explicit_operator_approval,
        "Explicit verification recovery lacks a valid operator approval intent"
    );
    let candidate_path = dir.join(candidate::CANDIDATE_NAME);
    let Some(candidate_bytes) = storage::read(&candidate_path, candidate::MAX_CANDIDATE_BYTES)?
    else {
        return Ok(false);
    };
    let current_sha256 = sha256(&candidate_bytes);
    let app_owned = application_owned.contains(&intent.command);
    anyhow::ensure!(
        app_owned
            && candidate.commands.contains(&intent.command)
            && safe_verification_command(&intent.command),
        "Explicit verification recovery command is not an application-owned safe gate"
    );
    if intent.consumed_candidate_sha256 == current_sha256 && candidate.in_flight.is_none() {
        storage::remove(&intent_path)?;
        return Ok(true);
    }
    anyhow::ensure!(
        intent.candidate_sha256 == current_sha256
            && candidate.in_flight.as_deref() == Some(intent.command.as_str())
            && candidate
                .commands
                .iter()
                .all(|command| safe_verification_command(command))
            && candidate.completed.iter().all(|check| {
                safe_verification_command(&check.command)
                    && candidate.commands.contains(&check.command)
            }),
        "Explicit verification recovery intent no longer matches its accepted report"
    );
    candidate.in_flight = None;
    candidate.save(dir)?;
    storage::remove(&intent_path)?;
    Ok(true)
}

pub(super) fn has_intent(dir: &Path) -> anyhow::Result<bool> {
    let intent_path = dir.join(EXPLICIT_RESUME_NAME);
    Ok(storage::read(&intent_path, 4096)?.is_some())
}

fn safe_verification_command(command: &str) -> bool {
    [
        "cargo +1.98.1 fmt --all --check",
        "cargo +1.98.1 nextest run --locked --all-targets --no-fail-fast",
        "cargo +1.98.1 test --locked --doc",
        "cargo +1.98.1 clippy --locked --all-targets -- -D warnings",
    ]
    .contains(&command)
        || crate::execution::docker::sandbox::is_report_offline_rust_command(command)
}

fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", sha2::Sha256::digest(bytes))
}
