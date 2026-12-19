use super::super::command::is_supported_libtest_command;
use super::{Handoff, tracked_test_filter};

#[cfg(test)]
pub(in super::super) fn clear_passed_focused_tests(
    buffer: &Handoff,
    command: &str,
    stdout: &str,
    stderr: &str,
) {
    if !is_supported_libtest_command(command) {
        return;
    }
    clear_passed_focused_tests_inner(buffer, command, stdout, stderr, None);
}

pub(in super::super) fn clear_passed_focused_tests_for_session(
    buffer: &Handoff,
    command: &str,
    stdout: &str,
    stderr: &str,
    session_id: &str,
) {
    if !is_supported_libtest_command(command) {
        return;
    }
    clear_passed_focused_tests_inner(buffer, command, stdout, stderr, Some(session_id));
}

fn clear_passed_focused_tests_inner(
    buffer: &Handoff,
    command: &str,
    stdout: &str,
    stderr: &str,
    session_id: Option<&str>,
) {
    let mut state = buffer.lock().unwrap_or_else(|error| error.into_inner());
    if session_id
        .is_some_and(|session_id| state.active_bridge_session_id.as_deref() != Some(session_id))
    {
        return;
    }
    let tracked = state
        .failures
        .iter()
        .filter(|failure| {
            tracked_test_filter(command).is_none_or(|filter| failure.name.contains(filter))
        })
        .map(|failure| failure.name.clone())
        .collect::<Vec<_>>();
    let compiler_filter = state
        .compiler_failure
        .as_ref()
        .map(|failure| failure.filter.clone());
    let deferred_names = state
        .focused_libtest_deferred_names
        .clone()
        .unwrap_or_default();
    let command_filter = tracked_test_filter(command);
    let mut failed = super::libtest_output::failed_tracked_libtest_names(stdout, &tracked);
    failed.extend(super::libtest_output::failed_tracked_libtest_names(
        stderr, &tracked,
    ));
    let mut passed = super::libtest_output::passed_libtest_names(stdout, &tracked);
    passed.extend(super::libtest_output::passed_libtest_names(
        stderr, &tracked,
    ));
    if !deferred_names.is_empty() {
        for output in [stdout, stderr] {
            failed.extend(super::libtest_output::failed_tracked_libtest_names(
                output,
                &deferred_names,
            ));
            passed.extend(super::libtest_output::passed_libtest_names(
                output,
                &deferred_names,
            ));
        }
    }
    if let Some(compiler_filter) = compiler_filter.as_deref() {
        let (compiler_failed, compiler_passed) = super::libtest_output::matching_libtest_names(
            [stdout, stderr],
            compiler_filter,
            command_filter,
            &tracked,
        );
        failed.extend(compiler_failed);
        passed.extend(compiler_passed);
    }
    failed.sort();
    failed.dedup();
    passed.sort();
    passed.dedup();
    passed.retain(|name| !failed.iter().any(|failed| failed == name));
    let mut executed = failed.clone();
    executed.extend(passed.iter().cloned());
    state
        .failures
        .retain(|failed| !passed.iter().any(|name| name == &failed.name));
    if state.compiler_failure.as_ref().is_some_and(|failure| {
        executed
            .iter()
            .any(|name| name.contains(failure.filter.as_str()))
    }) {
        state.compiler_failure = None;
    }
    let deferred_cases_passed = command_filter.is_none()
        && !deferred_names.is_empty()
        && deferred_names
            .iter()
            .all(|name| passed.iter().any(|passed| passed == name));
    if deferred_cases_passed && state.focused_libtest_deferral.take().is_some() {
        state.focused_libtest_deferred_names = None;
        state.focused_libtest_deferral_generation =
            state.focused_libtest_deferral_generation.wrapping_add(1);
    }
}

#[cfg(test)]
pub(in super::super::super) fn record_successful(buffer: &Handoff, command: &str) {
    record_successful_for_session_inner(buffer, command, None);
}

pub(in super::super::super) fn record_successful_for_session(
    buffer: &Handoff,
    command: &str,
    session_id: &str,
) {
    record_successful_for_session_inner(buffer, command, Some(session_id));
}

fn record_successful_for_session_inner(buffer: &Handoff, command: &str, session_id: Option<&str>) {
    if !is_read_only_source_inspection(command) {
        return;
    }
    let mut state = buffer.lock().unwrap_or_else(|error| error.into_inner());
    if session_id
        .is_some_and(|session_id| state.active_bridge_session_id.as_deref() != Some(session_id))
    {
        return;
    }
    state.failures.clear();
}

fn is_read_only_source_inspection(command: &str) -> bool {
    if command.len() > 512
        || !command.is_ascii()
        || command.contains(['\n', '\r', '\t', ';', '|', '&', '>', '<', '`', '$', '\\'])
    {
        return false;
    }
    let words = command.split(' ').collect::<Vec<_>>();
    let valid_word = |word: &str| {
        !word.is_empty()
            && word.bytes().all(|byte| {
                byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'/' | b':' | b'-')
            })
    };
    let has_source = words
        .iter()
        .any(|word| word.starts_with("src/") && word.ends_with(".rs"));
    has_source
        && match words.as_slice() {
            ["cat", path] => valid_word(path) && path.starts_with("src/") && path.ends_with(".rs"),
            ["rg", pattern, path] => {
                valid_word(pattern)
                    && valid_word(path)
                    && !pattern.starts_with('-')
                    && path.starts_with("src/")
                    && path.ends_with(".rs")
            }
            ["rg", "-n", pattern, path] => {
                valid_word(pattern)
                    && valid_word(path)
                    && !pattern.starts_with('-')
                    && path.starts_with("src/")
                    && path.ends_with(".rs")
            }
            ["sed", "-n", range, path] => {
                let range = range
                    .strip_prefix('\'')
                    .and_then(|range| range.strip_suffix('\''))
                    .unwrap_or(range);
                valid_word(path)
                    && range.ends_with('p')
                    && range[..range.len() - 1]
                        .split(',')
                        .all(|line| line.parse::<u32>().is_ok())
                    && path.starts_with("src/")
                    && path.ends_with(".rs")
            }
            _ => false,
        }
}
