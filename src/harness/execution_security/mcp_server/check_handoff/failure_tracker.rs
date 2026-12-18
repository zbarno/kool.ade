use super::{Handoff, contains_token_marker, tracked_test_filter};
use sha2::Digest;

mod compiler_diagnostic;

const MAX_TRACKED_TESTS: usize = 16;

pub(super) struct FailedTest {
    name: String,
    failures: u8,
}

pub(super) struct CompilerFailure {
    digest: [u8; 32],
    attempts: u8,
    filter: String,
    previous_strategy: Option<[u8; 32]>,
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
        if state.compiler_failure.as_ref().is_some_and(|failure| {
            (failure.filter.contains(filter) || filter.contains(failure.filter.as_str()))
                && failure.previous_strategy.as_ref() != Some(&digest)
        }) {
            state.compiler_failure = None;
        }
    }
    let affected = state
        .failures
        .iter()
        .any(|failed| failed.failures >= 2 && failed.name.contains(filter));
    let compiler_repeated = state.compiler_failure.as_ref().is_some_and(|failure| {
        failure.attempts >= 2
            && (failure.filter.contains(filter) || filter.contains(failure.filter.as_str()))
    });
    if compiler_repeated {
        Some("Deferred by Kool.ad/e: the same focused Rust compiler diagnostic recurred. Inspect the exact formatted source, assert that the intended replacement matches, and verify the resulting lines before compiling again; batch the outstanding edits. Check the diagnostic's code, source, and offending statement. After choosing a genuinely changed diagnostic strategy, include it in `diagnostic_strategy` with the next focused command. This command was not run and is not a test result.".into())
    } else {
        affected.then(|| {
            "Deferred by Kool.ad/e: this focused test filter intersects the same failed libtest cases from two earlier failed focused runs. Inspect the failure and verify that the intended edits actually applied. Inspect the relevant source boundary and derive expected inputs from the contract before retrying; do not continue tuning constants. After choosing a genuinely changed diagnostic strategy, include it in `diagnostic_strategy` with the next focused command. This command was not run and is not a test result.".into()
        })
    }
}

pub(super) fn record_failed_focused_test(
    buffer: &Handoff,
    command: &str,
    stdout: &str,
    stderr: &str,
) -> Option<String> {
    let filter = tracked_test_filter(command)?;
    let compiler =
        compiler_diagnostic::repeated(stdout).or_else(|| compiler_diagnostic::repeated(stderr));
    let mut names = failed_libtest_names(stdout);
    names.extend(failed_libtest_names(stderr));
    names.retain(|name| name.contains(filter));
    names.sort();
    names.dedup();
    if names.is_empty() && compiler.is_none() {
        return None;
    }

    let mut state = buffer.lock().unwrap_or_else(|error| error.into_inner());
    let mut compiler_repeated = false;
    if let Some(digest) = compiler {
        let same_failure = state.compiler_failure.as_ref().is_some_and(|failure| {
            failure.digest == digest
                && (failure.filter.contains(filter) || filter.contains(failure.filter.as_str()))
        });
        if same_failure {
            if let Some(failure) = &mut state.compiler_failure {
                failure.attempts = failure.attempts.saturating_add(1).min(2);
                compiler_repeated = failure.attempts >= 2;
            }
        } else {
            state.compiler_failure = Some(CompilerFailure {
                digest,
                attempts: 1,
                filter: filter.to_owned(),
                previous_strategy: state.diagnostic_strategy,
            });
        }
    }
    let mut repeated = false;
    for name in names {
        if let Some(failed) = state.failures.iter_mut().find(|failed| failed.name == name) {
            failed.failures = failed.failures.saturating_add(1).min(2);
            repeated |= failed.failures >= 2;
        } else if state.failures.len() < MAX_TRACKED_TESTS {
            state.failures.push(FailedTest { name, failures: 1 });
        }
    }
    if compiler.is_some() {
        return Some(if compiler_repeated {
            "Repeated Rust compiler error: verify the exact formatted source, assert the intended replacement matches, and inspect the resulting lines before another compile. Batch outstanding edits; a matching retry is blocked until a genuinely changed diagnostic strategy is supplied.".into()
        } else {
            "Actionable Rust compiler failure recorded. Before another compile, inspect the exact formatted source, assert the intended replacement matches, verify the resulting lines, and batch outstanding edits.".into()
        });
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
    let mut state = buffer.lock().unwrap_or_else(|error| error.into_inner());
    state
        .failures
        .retain(|failed| !passed.iter().any(|name| name == &failed.name));
    if (stdout.contains("test result: ok") || stderr.contains("test result: ok"))
        && state.compiler_failure.as_ref().is_some_and(|failure| {
            failure.filter.contains(filter) || filter.contains(failure.filter.as_str())
        })
    {
        state.compiler_failure = None;
    }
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
