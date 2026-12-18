use super::known_failure;
use super::{AcceptedCandidate, candidate, storage};
use serde::{Deserialize, Serialize};
use sha2::Digest;
use std::{collections::BTreeSet, path::Path};

mod terminal_failure;
pub(in crate::core::implementation::verification::prepare::recovery) use terminal_failure::terminal_failure_feedback;
#[cfg(test)]
pub(in crate::core::implementation::verification::prepare::recovery) use terminal_failure::test_terminal_failure_record_matches;

pub(super) const EXPLICIT_RESUME_NAME: &str = "verification-recovery/explicit-deadline-resume.json";

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ExplicitDeadlineResume {
    version: u32,
    explicit_operator_approval: bool,
    candidate_sha256: String,
    consumed_candidate_sha256: String,
    command: String,
    #[serde(default)]
    execution_id: Option<String>,
    #[serde(default)]
    cleanup_started: bool,
}

pub(in crate::core::implementation) fn arm_explicit_deadline_resume(
    dir: &Path,
) -> anyhow::Result<bool> {
    arm(dir, None, false)
}

pub(in crate::core::implementation) fn arm_explicit_local_verification_resume(
    dir: &Path,
    state: &crate::core::implementation::Implementation,
) -> anyhow::Result<bool> {
    arm(dir, Some(state), true)
}

fn arm(
    dir: &Path,
    state: Option<&crate::core::implementation::Implementation>,
    local_interrupted: bool,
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
    let execution_id = if local_interrupted {
        match state {
            Some(state) => {
                let Some(id) = matching_resume_record(state, command, &path)? else {
                    return Ok(false);
                };
                Some(id)
            }
            None => return Ok(false),
        }
    } else {
        None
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
    let existing_bytes = storage::read(&intent_path, 4096)?;
    if existing_bytes.is_none()
        && command == known_failure::REQUIRED_NEXTEST
        && let Some(execution_id) = execution_id.as_deref()
    {
        let Some(state) = state else {
            return Ok(false);
        };
        let Some(task_id) = state.task_uid.as_deref() else {
            return Ok(false);
        };
        let Some(latest) = crate::persistence::execution_records::latest_for_task(task_id)
            .map_err(anyhow::Error::msg)?
        else {
            return Ok(false);
        };
        let Some(record) = crate::persistence::execution_records::load(task_id, execution_id)
            .map_err(anyhow::Error::msg)?
        else {
            return Ok(false);
        };
        if latest.execution_id != execution_id {
            return Ok(false);
        }
        let terminal_failure = state
            .task_uid
            .as_deref()
            .zip(state.workspace_uid.as_deref())
            .zip(state.source_commit.as_deref())
            .is_some_and(|((task, project), source)| {
                terminal_failure::record_is_terminal_failure(
                    &record, task, project, source, command,
                )
            });
        if terminal_failure
            && candidate_modified_unix_ms(&path)
                .is_none_or(|modified| modified > record.started_at_unix_ms)
        {
            return Ok(false);
        }
    }
    if let Some(existing_bytes) = existing_bytes {
        let existing: ExplicitDeadlineResume = serde_json::from_slice(&existing_bytes)?;
        anyhow::ensure!(
            existing.version == 1 && existing.explicit_operator_approval,
            "Explicit verification recovery lacks a valid operator approval intent"
        );
        anyhow::ensure!(
            existing.candidate_sha256 == sha256(&bytes)
                && existing.command == command
                && existing.execution_id == execution_id,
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
        execution_id,
        cleanup_started: false,
    };
    storage::write(&intent_path, &serde_json::to_vec(&intent)?)?;
    Ok(true)
}

fn candidate_modified_unix_ms(path: &Path) -> Option<u64> {
    let modified = std::fs::metadata(path).ok()?.modified().ok()?;
    u64::try_from(
        modified
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_millis(),
    )
    .ok()
}

#[cfg(test)]
pub(in crate::core::implementation::verification::prepare) fn consume_explicit_deadline_resume(
    candidate: &mut AcceptedCandidate,
    dir: &Path,
    application_owned: &BTreeSet<String>,
) -> anyhow::Result<bool> {
    consume_explicit_resume(candidate, dir, application_owned, None)
}

pub(in crate::core::implementation::verification::prepare) fn consume_explicit_resume_for_state(
    candidate: &mut AcceptedCandidate,
    dir: &Path,
    application_owned: &BTreeSet<String>,
    state: &crate::core::implementation::Implementation,
) -> anyhow::Result<bool> {
    consume_explicit_resume(candidate, dir, application_owned, Some(state))
}

fn consume_explicit_resume(
    candidate: &mut AcceptedCandidate,
    dir: &Path,
    application_owned: &BTreeSet<String>,
    state: Option<&crate::core::implementation::Implementation>,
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
    if let Some(execution_id) = intent.execution_id.as_deref() {
        let Some(state) = state else {
            anyhow::bail!("Interrupted local verification recovery requires current task state");
        };
        anyhow::ensure!(
            matching_resume_record(state, &intent.command, &candidate_path)?.as_deref()
                == Some(execution_id),
            "Interrupted local verification execution record changed before recovery"
        );
    }
    anyhow::ensure!(
        (app_owned || intent.execution_id.is_some())
            && candidate.commands.contains(&intent.command)
            && safe_verification_command(&intent.command),
        "Explicit verification recovery command is not an application-owned safe gate"
    );
    if intent.consumed_candidate_sha256 == current_sha256 && candidate.in_flight.is_none() {
        if intent.command != known_failure::REQUIRED_NEXTEST || intent.execution_id.is_none() {
            storage::remove(&intent_path)?;
        }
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
    if intent.command != known_failure::REQUIRED_NEXTEST || intent.execution_id.is_none() {
        storage::remove(&intent_path)?;
    }
    Ok(true)
}

pub(super) fn clear_intent(dir: &Path) -> anyhow::Result<()> {
    storage::remove(&dir.join(EXPLICIT_RESUME_NAME))
}

pub(super) fn cleanup_started(dir: &Path) -> anyhow::Result<bool> {
    let Some(bytes) = storage::read(&dir.join(EXPLICIT_RESUME_NAME), 4096)? else {
        return Ok(false);
    };
    let intent: ExplicitDeadlineResume = serde_json::from_slice(&bytes)?;
    Ok(intent.cleanup_started)
}

pub(super) fn mark_cleanup_started(dir: &Path) -> anyhow::Result<()> {
    let path = dir.join(EXPLICIT_RESUME_NAME);
    let Some(bytes) = storage::read(&path, 4096)? else {
        anyhow::bail!("Validated verification cleanup intent disappeared");
    };
    let mut intent: ExplicitDeadlineResume = serde_json::from_slice(&bytes)?;
    anyhow::ensure!(
        intent.version == 1 && intent.explicit_operator_approval,
        "Explicit verification recovery lacks a valid operator approval intent"
    );
    intent.cleanup_started = true;
    storage::write(&path, &serde_json::to_vec(&intent)?)
}

fn matching_interrupted_record(
    state: &crate::core::implementation::Implementation,
    command: &str,
) -> anyhow::Result<Option<String>> {
    let (Some(task_id), Some(workspace_uid), Some(source_sha)) = (
        state.task_uid.as_deref(),
        state.workspace_uid.as_deref(),
        state.source_commit.as_deref(),
    ) else {
        return Ok(None);
    };
    let Some(latest) = crate::persistence::execution_records::latest_for_task(task_id)
        .map_err(anyhow::Error::msg)?
    else {
        return Ok(None);
    };
    let Some(record) = crate::persistence::execution_records::load(task_id, &latest.execution_id)
        .map_err(anyhow::Error::msg)?
    else {
        return Ok(None);
    };
    let matches = record.execution_id == latest.execution_id
        && interrupted_record_matches(task_id, workspace_uid, source_sha, command, &record);
    Ok(matches.then_some(record.execution_id))
}

fn matching_resume_record(
    state: &crate::core::implementation::Implementation,
    command: &str,
    candidate_path: &Path,
) -> anyhow::Result<Option<String>> {
    terminal_failure::matching_resume_record(state, command, candidate_path)
}

fn interrupted_record_matches(
    task_id: &str,
    workspace_uid: &str,
    source_sha: &str,
    command: &str,
    record: &crate::persistence::execution_records::ExecutionRecordV1,
) -> bool {
    let Some(request) = record.request.as_ref() else {
        return false;
    };
    let safe_command = safe_local_interrupted_command(command);
    record.validate().is_ok()
        && record.task_id == task_id
        && record.project_id == workspace_uid
        && request.project_id == workspace_uid
        && request.workspace.project_id == workspace_uid
        && request.workspace.task_id == task_id
        && record.workspace_source_sha == source_sha
        && request.workspace.source_sha == source_sha
        && record.state
            == crate::persistence::execution_records::ExecutionRecordStateV1::Interrupted
        && record.cleanup
            == crate::persistence::execution_records::ExecutionCleanupStateV1::Complete
        && record.command_started
        && record
            .result
            .as_ref()
            .is_some_and(interrupted_worker_disconnect)
        && request.mode == crate::execution::contract::ExecutionModeV1::Verification
        && matches!(
            &request.target.location,
            crate::execution::contract::TargetLocation::Local
        )
        && request.argv == ["sh", "-s"]
        && request.stdin.as_deref() == Some(command)
        && !request.private_files_attached
        && request.allowed_service_ports.is_empty()
        && request.broker_capability_ids.is_empty()
        && request.environment_allowlist.is_empty()
        && request.policy.validate_request(request).is_ok()
        && request.policy.validate().is_ok()
        && request.policy.mode() == crate::execution::contract::ExecutionModeV1::Verification
        && request.policy.network_service_ports().is_empty()
        && request.policy.approved_recipe_command().is_none()
        && request.policy.workspace_write_scope().is_none()
        && request.policy.command_capabilities().contains("cargo")
        && !request.policy.tool_capabilities().is_empty()
        && request.policy.tool_capabilities().iter().all(|tool| {
            matches!(
                tool.as_str(),
                "read_repository" | "write_repository" | "report_evidence"
            )
        })
        && request.dependency_cache_refs.len() == 1
        && request.dependency_cache_refs.iter().all(|reference| {
            reference.validate().is_ok()
                && reference.ecosystem
                    == crate::execution::contract::DependencyCacheEcosystemV1::Cargo
                && reference.project_id == workspace_uid
                && reference.task_id == task_id
                && reference.target_id == request.target.target_id
        })
        && safe_command
}

pub(super) fn safe_local_interrupted_command(command: &str) -> bool {
    crate::execution::docker::sandbox::is_report_offline_rust_command(command)
        && command
            .strip_prefix("cargo test --locked --offline --lib ")
            .is_some_and(|filter| !filter.is_empty() && filter.len() <= 128)
}

#[cfg(test)]
pub(super) fn test_interrupted_record_matches(
    task_id: &str,
    workspace_uid: &str,
    source_sha: &str,
    command: &str,
    record: &crate::persistence::execution_records::ExecutionRecordV1,
) -> bool {
    interrupted_record_matches(task_id, workspace_uid, source_sha, command, record)
}

pub(super) fn interrupted_worker_disconnect(
    result: &crate::execution::contract::ExecutionResultV1,
) -> bool {
    result.exit_code.is_none()
        && result.signal.is_none()
        && !result.timed_out
        && !result.cancelled
        && result.failure.as_ref().is_some_and(|failure| {
            failure.kind == crate::execution::errors::ExecutionErrorKind::WorkerDisconnected
                && failure.retryable
        })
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
