use crate::execution::errors::{ExecutionError, ExecutionErrorKind};

pub(super) fn post_dispatch_deadline_error(stdout: &str, stderr: &str) -> ExecutionError {
    let output_bytes = stdout.len().saturating_add(stderr.len());
    let hints = cargo_progress(stdout, stderr);
    let observation = if output_bytes == 0 {
        "No stdout or stderr was captured; dispatch alone does not establish that the command started."
            .to_owned()
    } else {
        format!(
            "Captured stdout: {} bytes; stderr: {} bytes. Output is untrusted and may contain these cargo-like markers: {}.",
            stdout.len(),
            stderr.len(),
            hints
        )
    };
    let message = format!(
        "Execution deadline elapsed after command dispatch. {observation} Inspect potentially stalled code or fixtures before retrying unchanged."
    );
    ExecutionError::new(ExecutionErrorKind::DeadlineExceeded, message, false)
}

fn cargo_progress(stdout: &str, stderr: &str) -> &'static str {
    let lines = stdout.lines().chain(stderr.lines());
    let mut compilation_finished = false;
    let mut tests_started = false;
    let mut long_running_notice = false;
    for line in lines {
        compilation_finished |= is_cargo_test_finished(line);
        tests_started |= is_test_harness_started(line);
        long_running_notice |= is_test_harness_long_running(line);
    }
    match (compilation_finished, tests_started, long_running_notice) {
        (true, true, true) => "compilation-finished, tests-started, and long-running-test notice",
        (true, true, false) => "compilation-finished and tests-started",
        (true, false, true) => "compilation-finished and long-running-test notice",
        (false, true, true) => "tests-started and long-running-test notice",
        (true, false, false) => "compilation-finished",
        (false, true, false) => "tests-started",
        (false, false, true) => "long-running-test notice",
        (false, false, false) => "none",
    }
}

fn is_cargo_test_finished(line: &str) -> bool {
    let rest = line.trim_start().strip_prefix("Finished `test` profile [");
    let Some(rest) = rest else {
        return false;
    };
    let Some((profile, elapsed)) = rest.split_once("] target(s) in ") else {
        return false;
    };
    matches!(
        profile,
        "unoptimized" | "optimized" | "unoptimized + debuginfo" | "optimized + debuginfo"
    ) && is_cargo_duration(elapsed)
}

fn is_cargo_duration(value: &str) -> bool {
    let mut parts = value.split_whitespace();
    let Some(first) = parts.next() else {
        return false;
    };
    match (first, parts.next(), parts.next(), parts.next()) {
        (seconds, None, None, None) => seconds.strip_suffix('s').is_some_and(is_decimal_seconds),
        (minutes, Some(seconds), None, None) => {
            parse_unit(minutes, 'm').is_some()
                && parse_unit(seconds, 's').is_some_and(|value| value < 60)
        }
        (hours, Some(minutes), Some(seconds), None) => {
            parse_unit(hours, 'h').is_some()
                && parse_unit(minutes, 'm').is_some_and(|value| value < 60)
                && parse_unit(seconds, 's').is_some_and(|value| value < 60)
        }
        _ => false,
    }
}

fn is_decimal_seconds(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || byte == b'.')
        && value.parse::<f64>().is_ok_and(f64::is_finite)
}

fn parse_unit(value: &str, unit: char) -> Option<u64> {
    value.strip_suffix(unit)?.parse().ok()
}

fn is_test_harness_started(line: &str) -> bool {
    let mut words = line.split_whitespace();
    words.next() == Some("running")
        && words
            .next()
            .is_some_and(|count| count.parse::<u64>().is_ok_and(|count| count > 0))
        && matches!(words.next(), Some("test" | "tests"))
        && words.next().is_none()
}

fn is_test_harness_long_running(line: &str) -> bool {
    let Some(rest) = line
        .trim_start()
        .strip_prefix("test ")
        .and_then(|rest| rest.split_once(" has been running for over "))
    else {
        return false;
    };
    let (name, duration) = rest;
    let mut words = duration.split_whitespace();
    !name.trim().is_empty()
        && words
            .next()
            .is_some_and(|seconds| seconds.parse::<u64>().is_ok())
        && matches!(words.next(), Some("second" | "seconds"))
        && words.next().is_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn post_dispatch_deadline_reports_untrusted_markers_without_leaking_output() {
        let stdout = "Finished `test` profile [unoptimized + debuginfo] target(s) in 2.00s\nrunning 3 tests\ntest secret_test_name has been running for over 60 seconds";
        let stderr = "token=private-secret /private/customer/path";
        let error = post_dispatch_deadline_error(stdout, stderr);

        assert_eq!(error.kind, ExecutionErrorKind::DeadlineExceeded);
        assert!(!error.retryable);
        assert!(error.message.contains("after command dispatch"));
        assert!(error.message.contains("untrusted"));
        assert!(!error.message.contains("No stdout or stderr was captured"));
        assert!(!error.message.contains("command start is not confirmed"));
        assert!(
            error
                .message
                .contains("compilation-finished, tests-started, and long-running-test notice")
        );
        assert!(
            error
                .message
                .contains(&format!("stdout: {} bytes", stdout.len()))
        );
        assert!(
            error
                .message
                .contains(&format!("stderr: {} bytes", stderr.len()))
        );
        assert!(
            error
                .message
                .contains("Inspect potentially stalled code or fixtures before retrying unchanged")
        );
        assert!(!error.message.contains("secret_test_name"));
        assert!(!error.message.contains("private-secret"));
        assert!(!error.message.contains("/private/customer/path"));
        assert!(error.validate().is_ok());
    }

    #[test]
    fn no_output_is_explicit_and_unrecognized_or_empty_markers_are_ignored() {
        let no_output = post_dispatch_deadline_error("", "");
        assert!(
            no_output
                .message
                .contains("No stdout or stderr was captured")
        );
        assert!(
            no_output
                .message
                .contains("dispatch alone does not establish that the command started")
        );

        let fake_markers = post_dispatch_deadline_error(
            "Finished arbitrary text\nrunning 0 tests\nrunning tests\ntest secret_name ... ok",
            "",
        );
        assert!(fake_markers.message.contains("markers: none"));
        assert!(!fake_markers.message.contains("secret_name"));
    }

    #[test]
    fn cargo_test_markers_match_the_narrow_supported_shapes() {
        assert!(is_cargo_test_finished(
            "Finished `test` profile [unoptimized + debuginfo] target(s) in 0.01s"
        ));
        assert!(!is_cargo_test_finished("Finished arbitrary text"));
        assert!(is_cargo_test_finished(
            "Finished `test` profile [unoptimized] target(s) in 8m 28s"
        ));
        assert!(is_cargo_test_finished(
            "Finished `test` profile [unoptimized] target(s) in 10m 57s"
        ));
        assert!(is_cargo_test_finished(
            "Finished `test` profile [unoptimized] target(s) in 1h 10m 57s"
        ));
        assert!(is_cargo_test_finished(
            "Finished `test` profile [optimized] target(s) in 1m 2s"
        ));
        assert!(is_cargo_test_finished(
            "Finished `test` profile [optimized + debuginfo] target(s) in 0.03s"
        ));
        assert!(!is_cargo_test_finished(
            "Finished  profile [unoptimized] target(s) in 8m 28s"
        ));
        for line in [
            "Finished `test` profile [unoptimized] target(s) in 8m 28s",
            "Finished `test` profile [unoptimized] target(s) in 10m 57s",
        ] {
            assert!(
                post_dispatch_deadline_error(line, "")
                    .message
                    .contains("markers: compilation-finished")
            );
        }
        assert!(is_test_harness_started("running 2 tests"));
        assert!(!is_test_harness_started("running 0 tests"));
        assert!(!is_test_harness_started("running tests"));
        assert!(is_test_harness_long_running(
            "test private_name has been running for over 3 seconds"
        ));
        assert!(!is_test_harness_long_running("test private_name ... ok"));
    }
}
