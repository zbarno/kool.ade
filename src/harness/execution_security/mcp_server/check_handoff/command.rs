pub(super) fn is_focused_offline_cargo_check(command: &str) -> bool {
    focused_test_filter(command).is_some()
        || matches!(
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

pub(super) fn focused_test_filter(command: &str) -> Option<&str> {
    focused_test_filter_with_limit(command, 100)
}

pub(super) fn tracked_test_filter(command: &str) -> Option<&str> {
    focused_test_filter_with_limit(command, 160)
}

pub(super) fn is_supported_libtest_command(command: &str) -> bool {
    if !command.is_ascii()
        || command.len() > 320
        || command.trim() != command
        || command.contains([
            '\n', '\r', '\t', ';', '|', '&', '>', '<', '`', '$', '\\', '\'',
        ])
        || command.contains("  ")
    {
        return false;
    }
    match command.split(' ').collect::<Vec<_>>().as_slice() {
        ["cargo", "test", "--locked", "--offline", "--lib"]
        | ["cargo", "+1.98.1", "test", "--locked", "--offline", "--lib"] => true,
        ["cargo", "test", "--locked", "--offline", "--lib", filter]
        | [
            "cargo",
            "+1.98.1",
            "test",
            "--locked",
            "--offline",
            "--lib",
            filter,
        ] => safe_libtest_filter(filter),
        _ => false,
    }
}

fn safe_libtest_filter(filter: &str) -> bool {
    !filter.is_empty()
        && filter.len() <= 160
        && crate::harness::safe_activity_text(filter) == filter
        && !contains_token_marker(filter)
        && filter
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b':'))
}

fn focused_test_filter_with_limit(command: &str, max_filter_len: usize) -> Option<&str> {
    if !command.is_ascii()
        || command.len() > 320
        || command.trim() != command
        || command.contains([
            '\n', '\r', '\t', ';', '|', '&', '>', '<', '`', '$', '\\', '\'',
        ])
        || command.contains("  ")
    {
        return None;
    }
    let words = command.split(' ').collect::<Vec<_>>();
    match words.as_slice() {
        ["cargo", "test", "--locked", "--offline", "--lib", filter]
        | [
            "cargo",
            "+1.98.1",
            "test",
            "--locked",
            "--offline",
            "--lib",
            filter,
        ] if safe_test_filter(filter, max_filter_len) => Some(filter),
        _ => None,
    }
}

fn safe_test_filter(filter: &str, max_len: usize) -> bool {
    !filter.is_empty()
        && filter.len() <= max_len
        && (filter.contains('_') || filter.contains("::"))
        && filter.split("::").all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        })
        && crate::harness::safe_activity_text(filter) == filter
        && !contains_token_marker(filter)
        && filter
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b':')
}

pub(super) fn contains_token_marker(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    [
        "ghp_",
        "gho_",
        "ghu_",
        "ghs_",
        "ghr_",
        "github_pat_",
        "xoxb-",
        "xoxp-",
        "aiza",
        "ya29.",
        "sk-",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
        || (value.len() >= 48 && value.starts_with("eyJ") && value.matches('.').count() >= 2)
}
