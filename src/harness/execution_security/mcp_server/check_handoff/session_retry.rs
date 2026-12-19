use super::{Handoff, failure_tracker};

pub(crate) fn record_failed_focused_test_with_source(
    buffer: &Handoff,
    command: &str,
    stdout: &str,
    stderr: &str,
    evidence: failure_tracker::FailureEvidence<'_>,
) -> Option<String> {
    failure_tracker::record_failed_focused_test_with_source_for_session(
        buffer, command, stdout, stderr, evidence,
    )
}

pub(crate) fn arm_changed_source_retry(
    buffer: &Handoff,
    source_digest: [u8; 32],
    request_sequence: u64,
    session_id: &str,
) {
    failure_tracker::arm_changed_source_retry_for_session(
        buffer,
        source_digest,
        request_sequence,
        session_id,
    );
}

pub(crate) fn expire_changed_source_retry_for_session(
    buffer: &Handoff,
    command: &str,
    session_id: &str,
) {
    failure_tracker::expire_retry_window_for_session(buffer, Some(command), session_id);
}

pub(crate) fn clear_changed_source_retry_for_session(buffer: &Handoff, session_id: &str) {
    failure_tracker::expire_retry_window_for_session(buffer, None, session_id);
}

pub(crate) fn record_successful_focused_check_for_session(
    buffer: &Handoff,
    command: &str,
    stdout: &str,
    stderr: &str,
    session_id: &str,
) {
    failure_tracker::clear_passed_focused_tests_for_session(
        buffer, command, stdout, stderr, session_id,
    );
    if !super::is_focused_offline_cargo_check(command) {
        return;
    }
    let mut state = buffer.lock().unwrap_or_else(|error| error.into_inner());
    if state.active_bridge_session_id.as_deref() != Some(session_id) {
        return;
    }
    if state.commands.len() < 8 && !state.commands.iter().any(|saved| saved == command) {
        state.commands.push(command.to_owned());
    }
}

pub(crate) fn reconcile_focused_test_passes_for_session(
    buffer: &Handoff,
    command: &str,
    stdout: &str,
    stderr: &str,
    session_id: &str,
) {
    failure_tracker::clear_passed_focused_tests_for_session(
        buffer, command, stdout, stderr, session_id,
    );
}

pub(crate) fn record_stage_out_archive_outcome_for_session(
    buffer: &Handoff,
    command: &str,
    failed: bool,
    session_id: &str,
) {
    use sha2::Digest as _;
    let command_sha256: [u8; 32] = sha2::Sha256::digest(command.as_bytes()).into();
    let mut state = buffer.lock().unwrap_or_else(|error| error.into_inner());
    if state.active_bridge_session_id.as_deref() != Some(session_id) {
        return;
    }
    if failed {
        state.stage_out_archive_command = Some(command_sha256);
    } else if state.stage_out_archive_command == Some(command_sha256)
        || super::is_cargo_test_or_check_outcome(command)
    {
        state.stage_out_archive_command = None;
    }
}

pub(crate) fn record_failed_focused_test_with_strategy_digest_for_session(
    buffer: &Handoff,
    command: &str,
    stdout: &str,
    stderr: &str,
    strategy_digest: Option<[u8; 32]>,
    session_id: &str,
) -> Option<String> {
    failure_tracker::record_failed_focused_test_with_strategy_digest_for_session(
        buffer,
        command,
        stdout,
        stderr,
        strategy_digest,
        session_id,
    )
}

pub(crate) fn record_successful_source_inspection_for_session(
    buffer: &Handoff,
    command: &str,
    session_id: &str,
) {
    failure_tracker::record_successful_source_inspection_for_session(buffer, command, session_id);
}

pub(crate) fn activate_changed_source_retry_session(buffer: &Handoff, session_id: &str) {
    let mut state = buffer.lock().unwrap_or_else(|error| error.into_inner());
    state.active_bridge_session_id = Some(session_id.to_owned());
    state.focused_libtest_deferral = None;
    state.focused_libtest_deferred_names = None;
    state.focused_libtest_deferral_generation =
        state.focused_libtest_deferral_generation.wrapping_add(1);
    failure_tracker::expire_all_retries(&mut state.failures);
}

pub(crate) fn deactivate_changed_source_retry_session(buffer: &Handoff, session_id: &str) {
    let mut state = buffer.lock().unwrap_or_else(|error| error.into_inner());
    if state.active_bridge_session_id.as_deref() == Some(session_id) {
        state.active_bridge_session_id = None;
        state.focused_libtest_deferred_names = None;
        state.focused_libtest_deferral_generation =
            state.focused_libtest_deferral_generation.wrapping_add(1);
        failure_tracker::expire_all_retries(&mut state.failures);
    }
}

pub(crate) fn changed_source_retry_session_is_active(buffer: &Handoff, session_id: &str) -> bool {
    buffer
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .active_bridge_session_id
        .as_deref()
        == Some(session_id)
}

pub(crate) fn check_before_focused_test_for_session(
    buffer: &Handoff,
    command: &str,
    diagnostic_strategy: Option<&str>,
    session_id: &str,
) -> Option<String> {
    let mut state = buffer.lock().unwrap_or_else(|error| error.into_inner());
    if state.active_bridge_session_id.as_deref() != Some(session_id) {
        return Some(
            "Execution request belongs to a superseded application session; command was not run."
                .into(),
        );
    }
    let focused_test_command = super::tracked_test_filter(command).is_some();
    if focused_test_command {
        state.focused_libtest_deferral = None;
        state.focused_libtest_deferred_names = None;
        state.focused_libtest_deferral_generation =
            state.focused_libtest_deferral_generation.wrapping_add(1);
    }
    let generation = state.focused_libtest_deferral_generation;
    drop(state);
    let (message, digest, deferred_names) = failure_tracker::check_before_command_with_deferral(
        buffer,
        command,
        diagnostic_strategy,
        Some(session_id),
    )?;
    if let Some(digest) = digest {
        let mut state = buffer.lock().unwrap_or_else(|error| error.into_inner());
        if focused_test_command
            && state.active_bridge_session_id.as_deref() == Some(session_id)
            && state.focused_libtest_deferral_generation == generation
        {
            state.focused_libtest_deferral = Some(digest);
            state.focused_libtest_deferred_names = deferred_names;
        }
    }
    Some(message)
}
