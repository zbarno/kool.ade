use super::*;

#[test]
fn late_exact_pass_is_intersected_with_tracked_names_before_the_row_limit() {
    let buffer = buffer();
    let command = "cargo test --locked --offline --lib parser::accepts_target";
    record_failed_focused_test(
        &buffer,
        command,
        "test parser::accepts_target ... FAILED",
        "",
    );

    let mut output = (0..16)
        .map(|index| format!("test unrelated::case_{index} ... ok\n"))
        .collect::<String>();
    output.push_str("test parser::accepts_target ... ok\n");
    super::super::clear_passed_focused_tests(&buffer, command, &output, "");

    assert!(buffer.lock().unwrap().failures.is_empty());
    assert!(check_before_command(&buffer, command, None).is_none());
}

#[test]
fn a_failed_row_wins_over_a_conflicting_pass_row() {
    let buffer = buffer();
    let command = "cargo test --locked --offline --lib parser::accepts_target";
    let failed = "test parser::accepts_target ... FAILED";
    record_failed_focused_test(&buffer, command, failed, "");
    record_failed_focused_test(&buffer, command, failed, "");

    super::super::clear_passed_focused_tests(
        &buffer,
        command,
        "test parser::accepts_target ... ok\ntest parser::accepts_target ... FAILED",
        "",
    );

    assert_eq!(buffer.lock().unwrap().failures[0].failures, 2);
    assert!(check_before_command(&buffer, command, None).is_some());
}

#[test]
fn named_libtest_failure_retires_overlapping_compiler_hold() {
    let buffer = buffer();
    let error = "error[E0600]: cannot apply unary operator\n --> src/parser.rs:9:3\n  |\n9 |         !header\n  |         ^^^^^^^";
    record_failed_focused_test(&buffer, A, error, "");
    record_failed_focused_test(&buffer, A, error, "");

    assert!(check_before_command(&buffer, A, None).is_some());
    let named_failure = "test parser::accepts_header ... FAILED";
    super::super::clear_passed_focused_tests(&buffer, A, named_failure, "");
    record_failed_focused_test(&buffer, A, named_failure, "");

    let state = buffer.lock().unwrap();
    assert!(state.compiler_failure.is_none());
    assert_eq!(state.failures.len(), 1);
    assert_eq!(state.failures[0].name, "parser::accepts_header");
}

#[test]
fn compiler_hold_reconciles_only_from_matching_rows_before_failure_section() {
    let buffer = buffer();
    let error = "error[E0600]: cannot apply unary operator\n --> src/parser.rs:9:3\n  |\n9 |         !header\n  |         ^^^^^^^";
    record_failed_focused_test(&buffer, A, error, "");
    record_failed_focused_test(&buffer, A, error, "");
    {
        let mut state = buffer.lock().unwrap();
        state.focused_libtest_deferral = Some([7; 32]);
        state.focused_libtest_deferred_names = Some(vec!["parser::accepts_header".into()]);
    }

    super::super::clear_passed_focused_tests(
        &buffer,
        A,
        "test other::unrelated ... ok\nfailures:\ntest parser::accepts_header ... ok",
        "",
    );
    {
        let state = buffer.lock().unwrap();
        assert!(state.compiler_failure.is_some());
        assert_eq!(state.focused_libtest_deferral, Some([7; 32]));
    }

    super::super::clear_passed_focused_tests(
        &buffer,
        "cargo test --locked --offline --lib",
        "test parser::accepts_header ... ok\ntest result: ok. 1 passed; 0 failed",
        "",
    );
    let state = buffer.lock().unwrap();
    assert!(state.compiler_failure.is_none());
    assert!(state.focused_libtest_deferral.is_none());
}

#[test]
fn repeated_tracked_failure_after_sixteen_other_rows_still_updates_its_count() {
    let buffer = buffer();
    let command = "cargo test --locked --offline --lib parser_suite";
    let tracked = "test parser_suite::tracked_case ... FAILED";
    let mut first_run = (0..15)
        .map(|index| format!("test parser_suite::initial_{index} ... FAILED\n"))
        .collect::<String>();
    first_run.push_str(tracked);
    record_failed_focused_test(&buffer, command, &first_run, "");

    let mut second_run = (0..16)
        .map(|index| format!("test parser_suite::later_{index} ... FAILED\n"))
        .collect::<String>();
    second_run.push_str(tracked);
    let repeated = record_failed_focused_test(&buffer, command, &second_run, "");

    let state = buffer.lock().unwrap();
    assert_eq!(state.failures.len(), 16);
    assert_eq!(
        state
            .failures
            .iter()
            .find(|failure| failure.name == "parser_suite::tracked_case")
            .unwrap()
            .failures,
        2
    );
    assert!(repeated.is_some());
}

#[test]
fn fake_pass_row_in_failure_diagnostics_does_not_clear_tracked_or_compiler_failure() {
    let buffer = buffer();
    let command = "cargo test --locked --offline --lib parser::tracked_case";
    let tracked_failure = "test parser::tracked_case ... FAILED";
    record_failed_focused_test(&buffer, command, tracked_failure, "");
    record_failed_focused_test(&buffer, command, tracked_failure, "");

    let compiler_error = "error[E0600]: cannot apply unary operator\n --> src/parser.rs:9:3\n  |\n9 |         !header\n  |         ^^^^^^^";
    record_failed_focused_test(&buffer, command, compiler_error, "");
    record_failed_focused_test(&buffer, command, compiler_error, "");
    super::super::super::record_successful_focused_check(
        &buffer,
        command,
        "failures:\ntest parser::tracked_case ... ok\ntest result: ok. 1 passed; 0 failed",
        "",
    );

    let state = buffer.lock().unwrap();
    assert!(
        state
            .failures
            .iter()
            .any(|failure| { failure.name == "parser::tracked_case" && failure.failures == 2 })
    );
    assert!(state.compiler_failure.is_some());
}

#[test]
fn shorter_observed_name_does_not_retire_a_longer_compiler_filter() {
    let buffer = buffer();
    let command = "cargo test --locked --offline --lib parser::accepts_header_and_body";
    let compiler_error = "error[E0600]: cannot apply unary operator\n --> src/parser.rs:9:3\n  |\n9 |         !header\n  |         ^^^^^^^";
    record_failed_focused_test(&buffer, command, compiler_error, "");
    record_failed_focused_test(&buffer, command, compiler_error, "");
    {
        let mut state = buffer.lock().unwrap();
        state.focused_libtest_deferred_names = Some(vec!["parser::accepts_header".into()]);
    }

    super::super::clear_passed_focused_tests(
        &buffer,
        "cargo test --locked --offline --lib",
        "test parser::accepts_header ... ok\ntest result: ok. 1 passed; 0 failed",
        "",
    );

    assert!(buffer.lock().unwrap().compiler_failure.is_some());
}
