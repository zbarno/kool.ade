use crate::{
    execution::{
        contract::{ExecutionModeV1, TargetLocation},
        session::{ExecutionOutput, ExecutionSession},
    },
    harness::execution_security::session_bridge::SessionBinding,
    persistence::execution_records::{ExecutionRecordStateV1, ExecutionRecordV1},
};
use sha2::Digest;
use std::collections::BTreeMap;

pub(super) struct VerifiedOutcome {
    pub(super) source_digest: [u8; 32],
    pub(super) request_sequence: u64,
    pub(super) session_id: String,
}

pub(super) fn load_verified_outcome(
    session: &ExecutionSession,
    binding: &SessionBinding,
    command: &str,
    output: &ExecutionOutput,
    successful_check: bool,
) -> Option<VerifiedOutcome> {
    if binding.access != "implementation"
        || (successful_check && (!is_exact_tests_check(command) || !is_clean_success(output)))
        || (!successful_check
            && (!is_focused_libtest(command)
                || output.result.unsuccessful_command_exit().is_none()))
        || session.verify_current_authorization().is_err()
    {
        return None;
    }
    let workspace = session.workspace();
    let record = crate::persistence::execution_records::load(
        &workspace.task_id,
        &output.result.execution_id,
    )
    .ok()??;
    let request = record.request.as_ref()?;
    if !matches_record(
        &record,
        request,
        session,
        binding,
        command,
        output,
        successful_check,
    ) {
        return None;
    }
    Some(VerifiedOutcome {
        source_digest: source_digest(record.workspace_manifest.as_deref()?)?,
        request_sequence: request.request_sequence,
        session_id: binding.session_id.clone(),
    })
}

fn matches_record(
    record: &ExecutionRecordV1,
    request: &crate::execution::contract::ExecutionRequestV1,
    session: &ExecutionSession,
    binding: &SessionBinding,
    command: &str,
    output: &ExecutionOutput,
    successful_check: bool,
) -> bool {
    let workspace = session.workspace();
    let Ok(owner) = crate::persistence::execution_records::owner_instance_id() else {
        return false;
    };
    let terminal_state = if successful_check {
        record.state == ExecutionRecordStateV1::Succeeded
    } else {
        record.state == ExecutionRecordStateV1::Failed
    };
    let result_ok = if successful_check {
        output.result.exit_code == Some(0)
            && output.result.signal.is_none()
            && !output.result.timed_out
            && !output.result.cancelled
            && output.result.failure.is_none()
    } else {
        output.result.unsuccessful_command_exit().is_some()
    };
    record.owner_instance_id == owner
        && record.task_id == workspace.task_id
        && record.project_id == workspace.project_id
        && record.workspace_source_sha == workspace.source_sha
        && record.destination_sha.as_deref() == session.destination_sha()
        && record.target_id == binding.target_id
        && record.image_digest
            == session
                .execution_image_digest()
                .ok()
                .as_deref()
                .unwrap_or("")
        && record.command_started
        && terminal_state
        && results_match_after_cleanup(record, &output.result)
        && request.schema_version == 1
        && request.execution_id == output.result.execution_id
        && request.authorization_generation == session.authorization_generation()
        && request.project_id == workspace.project_id
        && request.task_id == workspace.task_id
        && request.workspace == *workspace
        && request.destination_sha.as_deref() == session.destination_sha()
        && request.target.target_id == binding.target_id
        && request.target.location == TargetLocation::Local
        && binding.target_id == "local"
        && request.controller_target_id.is_none()
        && request.image_digest == record.image_digest
        && request.mode == ExecutionModeV1::Implementation
        && request.policy.mode() == ExecutionModeV1::Implementation
        && request.argv.len() == 2
        && request.argv[0] == "sh"
        && request.argv[1] == "-s"
        && request.stdin.as_deref() == Some(command)
        && request.request_sequence > 0
        && result_ok
}

fn results_match_after_cleanup(
    record: &ExecutionRecordV1,
    collected: &crate::execution::contract::ExecutionResultV1,
) -> bool {
    use crate::persistence::execution_records::ExecutionCleanupStateV1;

    if record.cleanup != ExecutionCleanupStateV1::Complete {
        return false;
    }
    let Some(persisted) = &record.result else {
        return false;
    };
    if persisted.phase_timings.cleanup_ms.is_none() {
        return false;
    }
    if collected.phase_timings.cleanup_ms.is_some() {
        return persisted == collected;
    }
    let mut normalized = persisted.clone();
    normalized.phase_timings.cleanup_ms = None;
    &normalized == collected
}

fn source_digest(
    entries: &[crate::persistence::execution_records::ExecutionWorkspaceEntryV1],
) -> Option<[u8; 32]> {
    // The manifest proves ordinary Rust source file bytes changed. It cannot
    // distinguish production code from inline #[cfg(test)] regions in that file.
    let mut files = BTreeMap::new();
    for entry in entries {
        if entry.relative_path == "src"
            && entry.kind
                == crate::persistence::execution_records::ExecutionWorkspaceEntryKindV1::Directory
            && entry.sha256.is_none()
            && entry.size_bytes == 0
            && entry.mode <= 0o777
        {
            continue;
        }
        let Some(eligible) = ordinary_source_path(&entry.relative_path) else {
            if entry.relative_path == "src"
                || entry.relative_path.starts_with("src/")
                || entry.relative_path.starts_with("src\\")
            {
                return None;
            }
            continue;
        };
        if !eligible {
            continue;
        }
        let digest = entry.sha256.as_deref()?;
        if entry.kind != crate::persistence::execution_records::ExecutionWorkspaceEntryKindV1::File
            || digest.len() != 64
            || !digest.bytes().all(|byte| byte.is_ascii_hexdigit())
            || files.insert(entry.relative_path.as_str(), digest).is_some()
        {
            return None;
        }
    }
    if files.is_empty() {
        return None;
    }
    let mut hash = sha2::Sha256::new();
    for (path, digest) in files {
        hash.update(path.as_bytes());
        hash.update([0]);
        hash.update(digest.to_ascii_lowercase().as_bytes());
        hash.update([0]);
    }
    Some(hash.finalize().into())
}

fn ordinary_source_path(path: &str) -> Option<bool> {
    if path == "src" || path.starts_with("src\\") {
        return None;
    }
    let Some(relative) = path.strip_prefix("src/") else {
        return Some(false);
    };
    if path.contains('\\') || relative.is_empty() {
        return None;
    }
    let parts = relative.split('/').collect::<Vec<_>>();
    if parts.iter().any(|part| {
        part.is_empty()
            || *part == "."
            || *part == ".."
            || !part
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
    }) {
        return None;
    }
    if !relative.ends_with(".rs") {
        return Some(false);
    }
    let filename = parts.last().copied().unwrap_or_default();
    let test_only = parts[..parts.len() - 1].iter().any(|part| {
        matches!(
            *part,
            "test" | "tests" | "fixture" | "fixtures" | "testdata" | "test_support"
        ) || part.starts_with("test_")
            || part.starts_with("fixture_")
            || part.ends_with("_test")
            || part.ends_with("_tests")
            || part.ends_with("_test_support")
            || part.ends_with("_fixture")
            || part.ends_with("_fixtures")
    });
    Some(
        !test_only
            && !matches!(
                filename,
                "test.rs" | "tests.rs" | "fixture.rs" | "fixtures.rs"
            )
            && !filename.starts_with("test_")
            && !filename.contains("fixture")
            && !filename.ends_with("_test_support.rs")
            && !filename.ends_with("_test.rs")
            && !filename.ends_with("_tests.rs"),
    )
}

fn is_focused_libtest(command: &str) -> bool {
    let words = command.split(' ').collect::<Vec<_>>();
    let filter = match words.as_slice() {
        ["cargo", "test", "--locked", "--offline", "--lib", filter]
        | [
            "cargo",
            "+1.98.1",
            "test",
            "--locked",
            "--offline",
            "--lib",
            filter,
        ] => *filter,
        _ => return false,
    };
    filter.len() <= 160
        && (filter.contains('_') || filter.contains("::"))
        && filter.split("::").all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        })
}

pub(super) fn is_exact_tests_check(command: &str) -> bool {
    matches!(
        command.split(' ').collect::<Vec<_>>().as_slice(),
        ["cargo", "check", "--locked", "--offline", "--tests"]
            | [
                "cargo",
                "+1.98.1",
                "check",
                "--locked",
                "--offline",
                "--tests"
            ]
    )
}

pub(super) fn is_clean_success(output: &ExecutionOutput) -> bool {
    output.result.exit_code == Some(0)
        && output.result.signal.is_none()
        && !output.result.timed_out
        && !output.result.cancelled
        && output.result.failure.is_none()
}

#[cfg(test)]
#[path = "retryguard/tests.rs"]
mod tests;
