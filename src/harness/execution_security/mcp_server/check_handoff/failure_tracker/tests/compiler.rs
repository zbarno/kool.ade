use super::*;
#[test]
fn repeated_compiler_diagnostic_ignores_shifted_line_numbers_and_inspection() {
    let buffer = buffer();
    let first = "error[E0600]: cannot apply unary operator `!`\n --> src/parser.rs:40:9\n  |\n40 |         !header\n  |         ^^^^^^^";
    let shifted = "error[E0600]: cannot apply unary operator `!`\n --> src/parser.rs:41:9\n  |\n41 |         !header\n  |         ^^^^^^^";
    let other = "error[E0600]: cannot apply unary operator `!`\n --> src/parser.rs:42:9\n  |\n42 |         !body\n  |         ^^^^^";
    assert!(
        record_failed_focused_test(&buffer, A, first, "")
            .unwrap()
            .contains("exact formatted source")
    );
    record_successful_source_inspection(&buffer, "sed -n '1,90p' src/parser.rs");
    assert!(
        record_failed_focused_test(&buffer, A, shifted, "")
            .unwrap()
            .contains("Repeated")
    );
    assert!(check_before_command(&buffer, A, None).is_some());
    assert!(
        check_before_command(
            &buffer,
            "cargo test --locked --offline --lib unrelated_case",
            None
        )
        .is_none()
    );
    assert!(check_before_command(&buffer, A, Some("replace using typed boundary proof")).is_none());
    assert!(
        record_failed_focused_test(&buffer, A, other, "")
            .unwrap()
            .contains("Actionable")
    );
}

#[test]
fn unrelated_and_infrastructure_failures_do_not_trigger_compiler_retry_block() {
    let buffer = buffer();
    for output in [
        "Docker daemon unavailable",
        "error[E0600]: failure without a source location",
    ] {
        assert!(record_failed_focused_test(&buffer, A, output, "").is_none());
    }
    assert!(check_before_command(&buffer, A, None).is_none());
}

#[test]
fn compiler_parser_rejects_malformed_or_cross_diagnostic_locations() {
    for output in [
        "prefix error[E0600]: embedded\n --> src/parser.rs:9:3\n  |\n9 | !header",
        "error[E600]: short code\n --> src/parser.rs:9:3\n  |\n9 | !header",
        "error[E0600]: bad line\n --> src/parser.rs:nope:3\n  |\n9 | !header",
        "error[E0600]: bad column\n --> src/parser.rs:9:nope\n  |\n9 | !header",
        "error[E0600]: mismatched gutter\n --> src/parser.rs:9:3\n  |\n10 | !header",
        "error[E0600]: no source\n --> src/parser.rs:9:3\nwarning: unrelated\n  |\n9 | !header",
        "error[E0600]: no source\nerror: aborting due to previous error\n --> src/parser.rs:9:3\n  |\n9 | !header",
    ] {
        assert!(
            super::super::compiler_diagnostic::repeated(output).is_none(),
            "{output}"
        );
    }
}

#[test]
fn unrelated_strategy_does_not_consume_compiler_strategy_or_clear_guard() {
    let buffer = buffer();
    let error =
        "error[E0600]: cannot apply unary operator\n --> src/parser.rs:9:3\n  |\n9 | !header";
    record_failed_focused_test(&buffer, A, error, "");
    record_failed_focused_test(&buffer, A, error, "");
    assert!(
        check_before_command(
            &buffer,
            "cargo test --locked --offline --lib unrelated_case",
            Some("derive unrelated boundary proof")
        )
        .is_none()
    );
    assert!(check_before_command(&buffer, A, None).is_some());
    assert!(check_before_command(&buffer, A, Some("derive unrelated boundary proof")).is_none());
}

#[test]
fn distinct_compiler_statement_does_not_count_as_a_repeat() {
    let buffer = buffer();
    let header =
        "error[E0600]: cannot apply unary operator\n --> src/parser.rs:9:3\n  |\n9 | !header";
    let body =
        "error[E0600]: cannot apply unary operator\n --> src/parser.rs:12:3\n  |\n12 | !body";
    record_failed_focused_test(&buffer, A, header, "");
    assert!(
        record_failed_focused_test(&buffer, A, body, "")
            .unwrap()
            .contains("Actionable")
    );
    assert!(check_before_command(&buffer, A, None).is_none());
    assert!(
        record_failed_focused_test(&buffer, A, body, "")
            .unwrap()
            .contains("Repeated")
    );
    assert!(check_before_command(&buffer, A, None).is_some());
}

#[test]
fn successful_focused_test_clears_compiler_failure() {
    let buffer = buffer();
    let error = "error[E0600]: cannot apply unary operator\n --> src/parser.rs:9:3\n  |\n9 | !header\n  | ^^^^^^^";
    record_failed_focused_test(&buffer, A, error, "");
    record_failed_focused_test(&buffer, A, error, "");
    super::super::super::record_successful_focused_check(
        &buffer,
        A,
        "test parser::accepts_header ... ok\ntest result: ok. 1 passed; 0 failed",
        "",
    );
    assert!(check_before_command(&buffer, A, None).is_none());
}
