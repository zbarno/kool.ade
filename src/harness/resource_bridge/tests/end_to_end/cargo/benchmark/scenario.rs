use crate::execution::session::ExecutionOutput;
use std::{fs, path::Path};

pub(super) fn probe_source(marker: &str, fail: bool) -> String {
    format!(
        "\n#[cfg(test)]\nmod cargo_cache_benchmark_probe {{\n    #[test]\n    fn {marker}() {{ assert_eq!(2 + 2, {}); }}\n}}\n",
        if fail { 5 } else { 4 }
    )
}

pub(super) fn prepare_source(
    library: &Path,
    marker: &str,
    assertion_failure: bool,
    compiler_error: bool,
) {
    let source = fs::read_to_string(library).expect("repository library source should exist");
    let mut probe = probe_source(marker, assertion_failure);
    if compiler_error {
        probe.push_str("\nfn cargo_cache_compile_probe() { let _: u8 = \"bad\"; }\n");
    }
    fs::write(library, format!("{source}{probe}")).unwrap();
}

pub(super) fn correct_source(
    library: &Path,
    assertion_failure: bool,
    compiler_error: bool,
    source_edit: bool,
    marker: &str,
) {
    if assertion_failure {
        let text = fs::read_to_string(library).unwrap();
        assert!(text.contains("assert_eq!(2 + 2, 5)"));
        fs::write(
            library,
            text.replace("assert_eq!(2 + 2, 5)", "assert_eq!(2 + 2, 4)"),
        )
        .unwrap();
    } else if compiler_error {
        let text = fs::read_to_string(library).unwrap();
        assert!(text.contains("let _: u8 = \"bad\""));
        fs::write(
            library,
            text.replace("let _: u8 = \"bad\"", "let _: u8 = 1"),
        )
        .unwrap();
    } else if source_edit {
        let mut text = fs::read_to_string(library).unwrap();
        assert_eq!("focused_probe_a".len(), marker.len());
        assert!(text.contains("focused_probe_a"));
        text = text.replacen("focused_probe_a", marker, 1);
        fs::write(library, text).unwrap();
    }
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

pub(super) fn assert_compiler_result(output: &ExecutionOutput, should_fail: bool) {
    let expected_exit = if should_fail { 101 } else { 0 };
    assert_eq!(
        output.result.exit_code,
        Some(expected_exit),
        "expected workspace check exit {expected_exit}: {}",
        output.stderr
    );
    if should_fail {
        assert!(
            output.stderr.contains("error[E0308]")
                && output.stderr.contains("src/lib.rs")
                && output.stderr.contains("could not compile"),
            "expected local Rust type error: {}",
            output.stderr
        );
    } else {
        assert!(
            !output.stderr.contains("error[E0308]"),
            "corrected source still has the compiler error: {}",
            output.stderr
        );
    }
}

pub(super) fn assert_dependency_reuse_progress(
    stderr: &str,
    compiler_error_probe: bool,
    attempt: usize,
    expected_warm_progress: usize,
) -> (usize, usize) {
    let packages = stderr
        .lines()
        .filter(|line| {
            let line = line.trim_start();
            line.starts_with("Compiling ")
                || (compiler_error_probe && line.starts_with("Checking "))
        })
        .collect::<Vec<_>>();
    let workspace_count = packages
        .iter()
        .filter(|line| line.split_whitespace().nth(1) == Some(env!("CARGO_PKG_NAME")))
        .count();
    let dependency_count = packages.len().saturating_sub(workspace_count);
    if attempt == 0 {
        assert!(
            dependency_count > 0,
            "cold attempt must compile/check dependencies"
        );
    } else {
        assert_eq!(
            dependency_count, 0,
            "warm attempt must compile/check no dependencies"
        );
        assert_eq!(
            workspace_count, expected_warm_progress,
            "warm attempt must report exactly the expected workspace package progress"
        );
    }
    (workspace_count, dependency_count)
}
