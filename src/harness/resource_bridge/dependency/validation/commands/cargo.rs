use crate::execution::docker::sandbox::is_bounded_cargo_nextest_command;

pub(crate) fn safe_cargo_restore_command(command: &str) -> bool {
    if command
        .chars()
        .any(|character| ";&|$`<>\\\n\r".contains(character))
    {
        return false;
    }
    if is_bounded_cargo_nextest_command(command) {
        return true;
    }
    let mut tokens = command.split_whitespace();
    if tokens.next() != Some("cargo") {
        return false;
    }
    let Some(mut operation) = tokens.next() else {
        return false;
    };
    let pinned_toolchain = operation == "+1.98.1";
    if pinned_toolchain {
        let Some(pinned_operation) = tokens.next() else {
            return false;
        };
        operation = pinned_operation;
    } else if operation.starts_with('+') {
        return false;
    }
    if !matches!(
        operation,
        "fetch" | "build" | "check" | "test" | "clippy" | "doc" | "bench"
    ) {
        return false;
    }
    let mut needs_value = false;
    let mut rustc_args = false;
    let mut filter_seen = false;
    let mut locked_seen = false;
    let mut filtered_switches_are_safe = true;
    for token in tokens {
        if rustc_args {
            if operation == "test" && !token.starts_with('-') {
                return false;
            }
            continue;
        }
        if token == "--" {
            rustc_args = true;
            continue;
        }
        if token == "--locked" {
            locked_seen = true;
        }
        if needs_value {
            if token.starts_with('-') {
                return false;
            }
            needs_value = false;
            continue;
        }
        if !token.starts_with('-') {
            let safe_test_filter =
                operation == "test" && locked_seen && !filter_seen && valid_test_filter(token);
            if !safe_test_filter {
                return false;
            }
            filter_seen = true;
            continue;
        }
        if operation == "test"
            && !matches!(
                token,
                "--locked"
                    | "--offline"
                    | "--lib"
                    | "--bins"
                    | "--tests"
                    | "--benches"
                    | "--examples"
                    | "--all-targets"
                    | "--no-run"
                    | "--ignored"
                    | "--include-ignored"
                    | "--exact"
                    | "--nocapture"
                    | "--quiet"
            )
        {
            filtered_switches_are_safe = false;
        }
        if matches!(
            token,
            "-p" | "--package" | "--features" | "-F" | "--exclude"
        ) {
            needs_value = true;
            continue;
        }
        if token == "--config"
            || token.starts_with("--config=")
            || token == "--registry"
            || token.starts_with("--registry=")
            || token == "--manifest-path"
            || token.starts_with("--manifest-path=")
            || token == "--target-dir"
            || token.starts_with("--target-dir=")
        {
            return false;
        }
    }
    !needs_value
        && (!pinned_toolchain || locked_seen)
        && (!filter_seen || filtered_switches_are_safe)
}

fn valid_test_filter(filter: &str) -> bool {
    filter.split("::").all(|segment| {
        !segment.is_empty()
            && segment
                .bytes()
                .next()
                .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_')
            && segment
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    })
}
