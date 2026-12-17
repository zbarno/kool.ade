use crate::execution::contract::ExecutionModeV1;

pub(crate) fn incremental_profile(mode: ExecutionModeV1, memory_bytes: u64) -> bool {
    mode == ExecutionModeV1::Implementation && memory_bytes > 8 * 1024 * 1024 * 1024
}

pub(crate) fn uses_bounded_rust_build(
    mode: ExecutionModeV1,
    argv: &[String],
    stdin: Option<&str>,
) -> bool {
    if !matches!(argv, [shell, flag] if shell == "sh" && flag == "-s") {
        return false;
    }
    let Some(script) = stdin else {
        return false;
    };
    match mode {
        ExecutionModeV1::Implementation => {
            uses_bounded_cargo_script(Some(script)) || uses_implementation_clippy_script(script)
        }
        ExecutionModeV1::Verification => {
            uses_locked_rust_verification_script(script) || is_report_offline_rust_command(script)
        }
        _ => false,
    }
}

/// Only stage the full read-only Git view for an implementation shell script
/// that contains a direct, supported inspection command. This keeps ordinary
/// shell commands and Cargo executions on the small index-only path.
pub(crate) fn uses_implementation_git_inspection(
    mode: ExecutionModeV1,
    argv: &[String],
    stdin: Option<&str>,
) -> bool {
    if mode != ExecutionModeV1::Implementation
        || !matches!(argv, [shell, flag] if shell == "sh" && flag == "-s")
    {
        return false;
    }
    let Some(script) = stdin else { return false };
    if script
        .split(['\n', ';', '|', '&'])
        .any(|command| command.trim().starts_with("cargo ") || command.trim() == "cargo")
    {
        return false;
    }
    script
        .split(['\n', ';', '|', '&'])
        .map(|command| command.trim().trim_start_matches(['(', ')']))
        .any(is_supported_git_inspection_command)
}

fn is_supported_git_inspection_command(command: &str) -> bool {
    let mut args = command.split_ascii_whitespace().peekable();
    if args.peek() == Some(&"env") {
        args.next();
    }
    while args.peek().is_some_and(|arg| {
        arg.split_once('=').is_some_and(|(name, _)| {
            !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        })
    }) {
        args.next();
    }
    if args.next() != Some("git") {
        return false;
    }
    let mut subcommand = args.next();
    loop {
        match subcommand {
            Some("-C" | "-c" | "--git-dir" | "--work-tree" | "--namespace") => {
                let _ = args.next();
                subcommand = args.next();
            }
            Some("--no-pager" | "--literal-pathspecs" | "--no-optional-locks") => {
                subcommand = args.next();
            }
            _ => break,
        }
    }
    matches!(
        subcommand,
        Some(
            "status"
                | "diff"
                | "log"
                | "show"
                | "rev-parse"
                | "branch"
                | "ls-files"
                | "cat-file"
                | "merge-base"
        )
    )
}

pub(crate) fn is_report_offline_rust_command(command: &str) -> bool {
    if command.contains([
        '\n', '\r', '\0', ';', '|', '&', '>', '<', '$', '`', '\\', '"', '\'', '(', ')',
    ]) {
        return false;
    }
    let tokens = command.split_ascii_whitespace().collect::<Vec<_>>();
    if tokens.join(" ") != command || tokens.first() != Some(&"cargo") {
        return false;
    }
    let mut index = 1;
    if tokens.get(index) == Some(&"+1.98.1") {
        index += 1;
    }
    match tokens.get(index..) {
        Some(["check", "--locked", "--offline", "--tests"]) => true,
        Some(["test", "--locked", "--offline", "--lib", filter]) => {
            !filter.is_empty()
                && !filter.starts_with('-')
                && filter
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b':'))
        }
        _ => false,
    }
}

fn uses_implementation_clippy_script(script: &str) -> bool {
    script == "cargo +1.98.1 clippy --locked --offline --all-targets -- -D warnings"
}

fn uses_locked_rust_verification_script(script: &str) -> bool {
    let command = locked_rust_verification_command(script);
    matches!(
        command,
        "cargo +1.98.1 nextest run --locked --all-targets --no-fail-fast"
            | "cargo +1.98.1 test --locked --doc"
            | "cargo +1.98.1 clippy --locked --all-targets -- -D warnings"
    )
}

pub(crate) fn uses_locked_rust_verification_nextest(script: &str) -> bool {
    locked_rust_verification_command(script)
        == "cargo +1.98.1 nextest run --locked --all-targets --no-fail-fast"
}

pub(crate) fn uses_locked_rust_verification_doc(script: &str) -> bool {
    locked_rust_verification_command(script) == "cargo +1.98.1 test --locked --doc"
}

fn locked_rust_verification_command(script: &str) -> &str {
    script
        .strip_prefix("export KOOLADE_TASK_REPOSITORY=/workspace; /bin/sh -c '")
        .and_then(|body| body.strip_suffix('\''))
        .unwrap_or(script)
}

pub(crate) fn uses_bounded_cargo_script(script: Option<&str>) -> bool {
    let Some(script) = script else {
        return false;
    };
    for wrapper_prefix in [
        "export KOOLADE_TASK_REPOSITORY=/workspace; export CARGO_BUILD_JOBS=1; /bin/sh -c '",
        "export KOOLADE_TASK_REPOSITORY=/workspace; /bin/sh -c '",
    ] {
        if let Some(command) = script
            .strip_prefix(wrapper_prefix)
            .and_then(|script| script.strip_suffix('\''))
        {
            return uses_bounded_cargo_command(command);
        }
    }
    uses_bounded_cargo_command(script)
}

fn uses_bounded_cargo_command(script: &str) -> bool {
    if script.is_empty()
        || script.lines().count() != 1
        || script.contains(['\n', '\r', '\0'])
        || script.contains([';', '|', '&', '>', '<', '$', '`', '\\', '"', '\'', '(', ')'])
    {
        return false;
    }
    let args = script.split_ascii_whitespace().collect::<Vec<_>>();
    if args.join(" ") != script {
        return false;
    }
    let mut index = 1;
    if args.first() != Some(&"cargo") {
        return false;
    }
    if args.get(index) == Some(&"+1.98.1") {
        index += 1;
    }
    if args.get(index) == Some(&"nextest") {
        return is_bounded_cargo_nextest_command(script);
    }
    let Some(&subcommand @ ("test" | "check")) = args.get(index) else {
        return false;
    };
    index += 1;
    if args.get(index) != Some(&"--locked") {
        return false;
    }
    index += 1;
    if args.get(index) == Some(&"--offline") {
        index += 1;
    }
    if subcommand == "check" && args[index..] == ["--tests"] {
        return true;
    }
    let mut saw_lib = false;
    let mut saw_filter = false;
    for arg in &args[index..] {
        if *arg == "--lib" && !saw_lib {
            saw_lib = true;
        } else if subcommand == "test" && saw_lib && !saw_filter && is_test_filter(arg) {
            saw_filter = true;
        } else {
            return false;
        }
    }
    true
}

#[cfg(test)]
#[path = "bounded_cargo/tests.rs"]
mod tests;

pub(crate) fn is_bounded_cargo_nextest_command(command: &str) -> bool {
    if command.contains([
        '\n', '\r', '\0', ';', '|', '&', '>', '<', '$', '`', '\\', '"', '\'', '(', ')',
    ]) {
        return false;
    }
    let tokens = command.split_ascii_whitespace().collect::<Vec<_>>();
    if tokens.join(" ") != command || tokens.first() != Some(&"cargo") {
        return false;
    }
    let mut index = 1;
    if tokens.get(index) == Some(&"+1.98.1") {
        index += 1;
    }
    if !tokens
        .get(index..)
        .is_some_and(|tail| tail.starts_with(&["nextest", "run"]))
    {
        return false;
    }
    index += 2;
    let args = &tokens[index..];
    if args.first() != Some(&"--locked") {
        return false;
    }
    let args = args.get(1..).unwrap_or_default();
    let args = if args.first() == Some(&"--offline") {
        &args[1..]
    } else {
        args
    };
    match args {
        ["--lib"] => true,
        ["--lib", filter] => is_simple_test_filter(filter),
        ["--all-targets", "--no-fail-fast"] => true,
        _ => false,
    }
}

fn is_simple_test_filter(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .next()
            .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_')
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

fn is_test_filter(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b':'))
}
