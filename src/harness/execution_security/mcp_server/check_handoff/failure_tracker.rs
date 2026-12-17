use super::{Handoff, contains_token_marker, tracked_test_filter};
use sha2::Digest;

const MAX_TRACKED_TESTS: usize = 16;

pub(super) struct FailedTest {
    name: String,
    failures: u8,
}

pub(super) fn check_before_command(
    buffer: &Handoff,
    command: &str,
    diagnostic_strategy: Option<&str>,
) -> Option<String> {
    let filter = tracked_test_filter(command)?;
    let mut state = buffer.lock().unwrap_or_else(|error| error.into_inner());
    if let Some(strategy) = diagnostic_strategy.filter(|strategy| safe_strategy(strategy)) {
        let digest: [u8; 32] = sha2::Sha256::digest(strategy.as_bytes()).into();
        if state.diagnostic_strategy.as_ref() != Some(&digest) {
            state.failures.clear();
            state.diagnostic_strategy = Some(digest);
        }
    }
    let affected = state
        .failures
        .iter()
        .any(|failed| failed.failures >= 2 && failed.name.contains(filter));
    affected.then(|| {
        "Deferred by Kool.ad/e: this focused test filter intersects the same failed libtest cases from two earlier failed focused runs. Inspect the failure and verify that the intended edits actually applied. Inspect the relevant source boundary and derive expected inputs from the contract before retrying; do not continue tuning constants. After choosing a genuinely changed diagnostic strategy, include it in `diagnostic_strategy` with the next focused command. This command was not run and is not a test result.".into()
    })
}

pub(super) fn record_failed_focused_test(
    buffer: &Handoff,
    command: &str,
    stdout: &str,
    stderr: &str,
) -> Option<String> {
    let filter = tracked_test_filter(command)?;
    let mut names = failed_libtest_names(stdout);
    names.extend(failed_libtest_names(stderr));
    names.retain(|name| name.contains(filter));
    names.sort();
    names.dedup();
    if names.is_empty() {
        return None;
    }

    let mut state = buffer.lock().unwrap_or_else(|error| error.into_inner());
    let mut repeated = false;
    for name in names {
        if let Some(failed) = state.failures.iter_mut().find(|failed| failed.name == name) {
            failed.failures = failed.failures.saturating_add(1).min(2);
            repeated |= failed.failures >= 2;
        } else if state.failures.len() < MAX_TRACKED_TESTS {
            state.failures.push(FailedTest { name, failures: 1 });
        }
    }
    repeated.then(|| {
        "The same focused libtest cases failed in two runs. Stop tuning constants: inspect the failure, verify that the intended edits actually applied, inspect the boundary, and derive representative inputs from the contract before retrying.".into()
    })
}

pub(super) fn clear_passed_focused_tests(
    buffer: &Handoff,
    command: &str,
    stdout: &str,
    stderr: &str,
) {
    let Some(filter) = tracked_test_filter(command) else {
        return;
    };
    let mut passed = passed_libtest_names(stdout);
    passed.extend(passed_libtest_names(stderr));
    passed.retain(|name| name.contains(filter));
    if passed.is_empty() {
        return;
    }
    let mut state = buffer.lock().unwrap_or_else(|error| error.into_inner());
    state
        .failures
        .retain(|failed| !passed.iter().any(|name| name == &failed.name));
}

pub(super) fn record_successful_source_inspection(buffer: &Handoff, command: &str) {
    if !is_read_only_source_inspection(command) {
        return;
    }
    buffer
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .failures
        .clear();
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

fn failed_libtest_names(output: &str) -> Vec<String> {
    output
        .lines()
        .take(512)
        .take_while(|line| *line != "failures:")
        .filter_map(|line| {
            let record = line.strip_prefix("test ")?;
            let (name, status) = record.split_once(" ... ")?;
            (status.trim() == "FAILED" && safe_test_name(name)).then(|| name.to_owned())
        })
        .take(MAX_TRACKED_TESTS)
        .collect()
}

fn passed_libtest_names(output: &str) -> Vec<String> {
    output
        .lines()
        .take(512)
        .filter_map(|line| {
            let record = line.strip_prefix("test ")?;
            let (name, status) = record.split_once(" ... ")?;
            (status.trim() == "ok" && safe_test_name(name)).then(|| name.to_owned())
        })
        .take(MAX_TRACKED_TESTS)
        .collect()
}

fn safe_test_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 160
        && name.is_ascii()
        && !name.starts_with(':')
        && !name.ends_with(':')
        && !name.contains(":::")
        && crate::harness::safe_activity_text(name) == name
        && !contains_token_marker(name)
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b':'))
}

fn safe_strategy(strategy: &str) -> bool {
    !strategy.is_empty()
        && strategy.len() <= 256
        && strategy.trim() == strategy
        && strategy.is_ascii()
        && strategy.bytes().all(|byte| (b' '..=b'~').contains(&byte))
        && crate::harness::safe_activity_text(strategy) == strategy
}

#[cfg(test)]
#[path = "failure_tracker/tests.rs"]
mod tests;
