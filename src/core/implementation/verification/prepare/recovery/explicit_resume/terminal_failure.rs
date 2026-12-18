use super::{EXPLICIT_RESUME_NAME, ExplicitDeadlineResume, matching_interrupted_record, storage};
use std::path::Path;

pub(super) fn matching_resume_record(
    state: &crate::core::implementation::Implementation,
    command: &str,
    _candidate_path: &Path,
) -> anyhow::Result<Option<String>> {
    if let Some(id) = matching_interrupted_record(state, command)? {
        return Ok(Some(id));
    }
    if command != super::known_failure::REQUIRED_NEXTEST {
        return Ok(None);
    }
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
        && terminal_failure_record_matches(&record, task_id, workspace_uid, source_sha, command);
    Ok(matches.then_some(record.execution_id))
}

pub(in crate::core::implementation::verification::prepare::recovery) fn terminal_failure_feedback(
    dir: &Path,
    state: &crate::core::implementation::Implementation,
) -> anyhow::Result<Option<String>> {
    let Some(bytes) = storage::read(&dir.join(EXPLICIT_RESUME_NAME), 4096)? else {
        return Ok(None);
    };
    let intent: ExplicitDeadlineResume = serde_json::from_slice(&bytes)?;
    if intent.version != 1 || !intent.explicit_operator_approval {
        return Ok(None);
    }
    if intent.command != super::known_failure::REQUIRED_NEXTEST {
        return Ok(None);
    }
    let (Some(task), Some(project), Some(source), Some(id)) = (
        state.task_uid.as_deref(),
        state.workspace_uid.as_deref(),
        state.source_commit.as_deref(),
        intent.execution_id.as_deref(),
    ) else {
        return Ok(None);
    };
    let Some(latest) =
        crate::persistence::execution_records::latest_for_task(task).map_err(anyhow::Error::msg)?
    else {
        return Ok(None);
    };
    if latest.execution_id != id {
        return Ok(None);
    }
    let Some(record) =
        crate::persistence::execution_records::load(task, id).map_err(anyhow::Error::msg)?
    else {
        return Ok(None);
    };
    if record.execution_id != id
        || !terminal_failure_record_matches(&record, task, project, source, &intent.command)
    {
        return Ok(None);
    }
    let events = crate::persistence::execution_records::load_events(
        task,
        id,
        crate::execution::contract::EventPageRequestV1::new(
            record.event_cursor.saturating_sub(256),
            256,
        )?,
    )
    .map_err(anyhow::Error::msg)?;
    let output = events
        .into_iter()
        .filter_map(|event| match event.event {
            crate::execution::contract::ExecutionEventKindV1::Stdout { chunk }
            | crate::execution::contract::ExecutionEventKindV1::Stderr { chunk } => Some(chunk),
            _ => None,
        })
        .collect::<String>();
    let excerpt = failing_excerpt(&output);
    let excerpt = if excerpt.is_empty() {
        "No failing test excerpt was present in the execution event log."
    } else {
        &excerpt
    };
    Ok(Some(format!(
        "The accepted verification candidate's required nextest execution completed with exit code 100 and cleanup complete. This is a known failure, never success. Continue the original implementation task and correct its in-scope cause using this untrusted, redacted execution excerpt. Preserve existing work, approvals, successful receipts, and the accepted command plan. Do not replay the unchanged full suite before correcting; required gates remain mandatory afterward.\n[execution-id:{}]\nCommand: {}\nUntrusted failing test excerpt:\n{}",
        id,
        intent.command,
        excerpt.chars().take(1500).collect::<String>()
    )))
}

fn failing_excerpt(output: &str) -> String {
    crate::error::redact_secrets(output)
        .lines()
        .filter(|line| {
            let lower = line.to_ascii_lowercase();
            lower.contains("fail [")
                || lower.contains("panicked at")
                || lower.contains("assertion failed")
        })
        .take(12)
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
#[test]
fn late_failure_survives_large_event_tail_before_excerpt_limit() {
    let output = format!(
        "{}\npanicked at byte 46576\n",
        "ordinary output\n".repeat(5000)
    );
    assert!(failing_excerpt(&output).contains("panicked at byte 46576"));
}

fn terminal_failure_record_matches(
    record: &crate::persistence::execution_records::ExecutionRecordV1,
    task: &str,
    project: &str,
    source: &str,
    command: &str,
) -> bool {
    record.validate().is_ok()
        && record.task_id == task
        && record.project_id == project
        && record.workspace_source_sha == source
        && record.state == crate::persistence::execution_records::ExecutionRecordStateV1::Failed
        && record.cleanup
            == crate::persistence::execution_records::ExecutionCleanupStateV1::Complete
        && record.command_started
        && record.exit_code == Some(100)
        && record.result.as_ref().is_some_and(|r| {
            r.exit_code == Some(100)
                && r.signal.is_none()
                && !r.timed_out
                && !r.cancelled
                && r.failure.as_ref().is_some_and(|failure| {
                    failure == &crate::execution::errors::ExecutionError::unsuccessful_command()
                })
        })
        && record.request.as_ref().is_some_and(|r| {
            r.project_id == project
                && r.workspace.task_id == task
                && r.workspace.project_id == project
                && r.workspace.source_sha == source
                && r.argv == ["sh", "-s"]
                && r.stdin.as_deref() == Some(command)
                && r.mode == crate::execution::contract::ExecutionModeV1::Verification
                && matches!(
                    &r.target.location,
                    crate::execution::contract::TargetLocation::Local
                )
                && !r.private_files_attached
                && r.allowed_service_ports.is_empty()
                && r.broker_capability_ids.is_empty()
                && r.environment_allowlist.is_empty()
                && r.policy.validate_request(r).is_ok()
                && r.policy.validate().is_ok()
                && r.policy.mode() == crate::execution::contract::ExecutionModeV1::Verification
                && r.policy.network_service_ports().is_empty()
                && r.policy.approved_recipe_command().is_none()
                && r.policy.workspace_write_scope().is_none()
                && r.policy.command_capabilities().contains("cargo")
                && !r.policy.tool_capabilities().is_empty()
                && r.policy.tool_capabilities().iter().all(|tool| {
                    matches!(
                        tool.as_str(),
                        "read_repository" | "write_repository" | "report_evidence"
                    )
                })
                && r.dependency_cache_refs.len() == 1
                && r.dependency_cache_refs.iter().all(|reference| {
                    reference.validate().is_ok()
                        && reference.ecosystem
                            == crate::execution::contract::DependencyCacheEcosystemV1::Cargo
                        && reference.project_id == project
                        && reference.task_id == task
                        && reference.target_id == r.target.target_id
                })
        })
}

pub(super) fn record_is_terminal_failure(
    record: &crate::persistence::execution_records::ExecutionRecordV1,
    task: &str,
    project: &str,
    source: &str,
    command: &str,
) -> bool {
    terminal_failure_record_matches(record, task, project, source, command)
}

#[cfg(test)]
pub(in crate::core::implementation::verification::prepare::recovery) fn test_terminal_failure_record_matches(
    record: &crate::persistence::execution_records::ExecutionRecordV1,
    command: &str,
) -> bool {
    terminal_failure_record_matches(
        record,
        &record.task_id,
        &record.project_id,
        &record.workspace_source_sha,
        command,
    )
}
