use super::{Handoff, failure_tracker, is_cargo_test_or_check_outcome};

pub(crate) fn record_successful_focused_check(
    buffer: &Handoff,
    command: &str,
    stdout: &str,
    stderr: &str,
) {
    failure_tracker::clear_passed_focused_tests(buffer, command, stdout, stderr);
    if !super::is_focused_offline_cargo_check(command) {
        return;
    }
    let mut commands = buffer.lock().unwrap_or_else(|error| error.into_inner());
    if commands.commands.len() < 8 && !commands.commands.iter().any(|saved| saved == command) {
        commands.commands.push(command.to_owned());
    }
}

pub(crate) fn record_stage_out_archive_outcome(buffer: &Handoff, command: &str, failed: bool) {
    use sha2::Digest as _;
    let command_sha256: [u8; 32] = sha2::Sha256::digest(command.as_bytes()).into();
    let mut state = buffer.lock().unwrap_or_else(|error| error.into_inner());
    if failed {
        state.stage_out_archive_command = Some(command_sha256);
    } else if state.stage_out_archive_command == Some(command_sha256)
        || is_cargo_test_or_check_outcome(command)
    {
        state.stage_out_archive_command = None;
    }
}

pub(crate) fn record_failed_focused_test_with_strategy_digest(
    buffer: &Handoff,
    command: &str,
    stdout: &str,
    stderr: &str,
    strategy_digest: Option<[u8; 32]>,
) -> Option<String> {
    failure_tracker::record_failed_focused_test_with_strategy_digest(
        buffer,
        command,
        stdout,
        stderr,
        strategy_digest,
    )
}

pub(crate) fn check_before_focused_test(
    buffer: &Handoff,
    command: &str,
    diagnostic_strategy: Option<&str>,
) -> Option<String> {
    failure_tracker::check_before_command(buffer, command, diagnostic_strategy)
}

pub(crate) fn record_successful_source_inspection(buffer: &Handoff, command: &str) {
    failure_tracker::record_successful_source_inspection(buffer, command);
}
