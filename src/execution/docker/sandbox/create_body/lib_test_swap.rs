pub(super) fn is_exact_lib_test(script: Option<&str>) -> bool {
    let Some(script) = script else { return false };
    if !super::super::bounded_cargo::uses_bounded_cargo_script(Some(script)) {
        return false;
    }
    let args = script.split_ascii_whitespace().collect::<Vec<_>>();
    matches!(args.as_slice(), ["cargo", "test", "--locked", "--offline", "--lib", filter]
        if !filter.is_empty()
            && filter.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b':')))
}

#[cfg(test)]
mod tests {
    use super::is_exact_lib_test;

    #[test]
    fn accepts_only_raw_locked_offline_lib_test_with_one_filter() {
        assert!(is_exact_lib_test(Some(
            "cargo test --locked --offline --lib issue_source::tests"
        )));
        for command in [
            "cargo test --locked --offline --lib",
            "cargo test --locked --offline --lib issue_source::tests other",
            "cargo test --locked --lib issue_source::tests",
            "export X=1; cargo test --locked --offline --lib issue_source::tests",
            "/bin/sh -c 'cargo test --locked --offline --lib issue_source::tests'",
        ] {
            assert!(!is_exact_lib_test(Some(command)), "{command}");
        }
    }
}
