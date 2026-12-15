use crate::execution::session::ExecutionOutput;

pub(super) fn probe_source(marker: &str, fail: bool) -> String {
    format!(
        "\n#[cfg(test)]\nmod cargo_cache_benchmark_probe {{\n    #[test]\n    fn {marker}() {{ assert_eq!(2 + 2, {}); }}\n}}\n",
        if fail { 5 } else { 4 }
    )
}

pub(super) fn assert_test_result(output: &ExecutionOutput, marker: &str, should_fail: bool) {
    let expected_exit = if should_fail { 101 } else { 0 };
    assert_eq!(
        output.result.exit_code,
        Some(expected_exit),
        "expected focused test exit {expected_exit}: {}",
        output.stderr
    );
    if should_fail {
        assert!(
            output.stdout.contains("test result: FAILED")
                && output.stdout.contains(&format!(
                    "test cargo_cache_benchmark_probe::{marker} ... FAILED"
                ))
                && output.stdout.contains("1 failed;"),
            "expected exactly one failed test: {}",
            output.stdout
        );
    } else {
        let test_name = format!("test cargo_cache_benchmark_probe::{marker} ... ok");
        assert!(
            output.stdout.contains(&test_name),
            "expected `{test_name}`: {}",
            output.stdout
        );
        assert!(
            output.stdout.contains("1 passed;"),
            "expected exactly one passing test: {}",
            output.stdout
        );
    }
}
