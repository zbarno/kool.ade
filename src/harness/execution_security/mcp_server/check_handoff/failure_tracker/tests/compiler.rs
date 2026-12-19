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
    let (_, focused_deferral, deferred_names) =
        super::super::check_before_command_with_deferral(&buffer, A, None, None).unwrap();
    assert!(focused_deferral.is_none());
    assert!(deferred_names.is_none());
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
fn repeated_compiler_failure_keeps_the_actual_request_strategy_guarded() {
    let buffer = buffer();
    let error =
        "error[E0600]: cannot apply unary operator\n --> src/parser.rs:9:3\n  |\n9 | !header";
    let strategy = "derive the fix from the focused compiler diagnostic";
    let digest = strategy_digest(strategy);
    record_failed_focused_test_with_strategy_digest(&buffer, A, error, "", digest);
    record_failed_focused_test_with_strategy_digest(&buffer, A, error, "", digest);

    assert!(check_before_command(&buffer, A, Some(strategy)).is_some());
}

#[test]
fn compiler_strategy_cannot_return_to_an_already_admitted_strategy() {
    let buffer = buffer();
    let error =
        "error[E0600]: cannot apply unary operator\n --> src/parser.rs:9:3\n  |\n9 | !header";
    let strategy_a = "inspect compiler boundary and derive typed replacement";
    let strategy_b = "trace diagnostic into the parser entry point";
    let digest_a = strategy_digest(strategy_a);
    let digest_b = strategy_digest(strategy_b);
    record_failed_focused_test_with_strategy_digest(&buffer, A, error, "", digest_a);
    record_failed_focused_test_with_strategy_digest(&buffer, A, error, "", digest_a);

    assert!(check_before_command(&buffer, A, Some(strategy_b)).is_none());
    record_failed_focused_test_with_strategy_digest(&buffer, A, error, "", digest_b);
    assert!(check_before_command(&buffer, A, Some(strategy_a)).is_some());
}

#[test]
fn dispatched_compiler_strategy_is_reserved_until_its_matching_failure() {
    let buffer = buffer();
    let error =
        "error[E0600]: cannot apply unary operator\n --> src/parser.rs:9:3\n  |\n9 | !header";
    let strategy_a = "inspect compiler boundary and derive typed replacement";
    let strategy_b = "trace diagnostic into the parser entry point";
    let digest_a = strategy_digest(strategy_a).expect("valid strategy has a digest");
    let digest_b = strategy_digest(strategy_b).expect("valid strategy has a digest");
    record_failed_focused_test_with_strategy_digest(&buffer, A, error, "", Some(digest_a));
    record_failed_focused_test_with_strategy_digest(&buffer, A, error, "", Some(digest_a));

    assert!(check_before_command(&buffer, A, Some(strategy_b)).is_none());
    {
        let state = buffer.lock().unwrap();
        let failure = state.compiler_failure.as_ref().unwrap();
        assert_eq!(failure.attempts, 2);
        assert_eq!(failure.strategy_digest, Some(digest_a));
        assert!(failure.accepted_strategies.contains(&digest_b));
    }
    // A retry after an interrupted or zero case B dispatch stays admissible.
    assert!(check_before_command(&buffer, A, Some(strategy_b)).is_none());

    record_failed_focused_test_with_strategy_digest(&buffer, A, error, "", Some(digest_b));
    {
        let state = buffer.lock().unwrap();
        let failure = state.compiler_failure.as_ref().unwrap();
        assert_eq!(failure.attempts, 1);
        assert_eq!(failure.strategy_digest, Some(digest_b));
    }
    assert!(check_before_command(&buffer, A, Some(strategy_b)).is_none());
    record_failed_focused_test_with_strategy_digest(&buffer, A, error, "", Some(digest_b));
    assert!(check_before_command(&buffer, A, Some(strategy_b)).is_some());
}

#[test]
fn saturated_compiler_strategy_history_preserves_block_and_pending_retry() {
    let buffer = buffer();
    let error =
        "error[E0600]: cannot apply unary operator\n --> src/parser.rs:9:3\n  |\n9 | !header";
    let current = [1; 32];
    let unrecorded = [99; 32];
    record_failed_focused_test_with_strategy_digest(&buffer, A, error, "", Some(current));
    {
        let mut state = buffer.lock().unwrap();
        let failure = state.compiler_failure.as_mut().unwrap();
        failure.accepted_strategies = (1..=super::super::MAX_ACCEPTED_STRATEGIES)
            .map(|value| [value as u8; 32])
            .collect();
    }

    record_failed_focused_test_with_strategy_digest(&buffer, A, error, "", Some(unrecorded));
    {
        let state = buffer.lock().unwrap();
        let failure = state.compiler_failure.as_ref().unwrap();
        assert_eq!(failure.attempts, 2);
        assert_eq!(failure.strategy_digest, Some(current));
        assert!(!failure.accepted_strategies.contains(&unrecorded));
    }
    assert!(check_before_command(&buffer, A, Some("unrecorded compiler strategy")).is_some());

    {
        let mut state = buffer.lock().unwrap();
        state
            .compiler_failure
            .as_mut()
            .unwrap()
            .pending_strategies
            .push(unrecorded);
    }
    record_failed_focused_test_with_strategy_digest(&buffer, A, error, "", Some(unrecorded));
    let state = buffer.lock().unwrap();
    let failure = state.compiler_failure.as_ref().unwrap();
    assert_eq!(failure.attempts, 1);
    assert_eq!(failure.strategy_digest, Some(unrecorded));
    assert!(!failure.pending_strategies.contains(&unrecorded));
}

#[test]
fn third_compiler_strategy_cannot_reopen_the_first_admitted_strategy() {
    let buffer = buffer();
    let error =
        "error[E0600]: cannot apply unary operator\n --> src/parser.rs:9:3\n  |\n9 | !header";
    let strategies = [
        "inspect compiler boundary and derive typed replacement",
        "trace diagnostic into the parser entry point",
        "derive correction from the source location and type",
    ];
    let digest = |strategy| strategy_digest(strategy);
    for _ in 0..2 {
        record_failed_focused_test_with_strategy_digest(
            &buffer,
            A,
            error,
            "",
            digest(strategies[0]),
        );
    }
    assert!(check_before_command(&buffer, A, Some(strategies[1])).is_none());
    record_failed_focused_test_with_strategy_digest(&buffer, A, error, "", digest(strategies[1]));
    assert_eq!(
        buffer
            .lock()
            .unwrap()
            .compiler_failure
            .as_ref()
            .unwrap()
            .attempts,
        1
    );
    record_failed_focused_test_with_strategy_digest(&buffer, A, error, "", digest(strategies[1]));
    assert!(check_before_command(&buffer, A, Some(strategies[2])).is_none());
    record_failed_focused_test_with_strategy_digest(&buffer, A, error, "", digest(strategies[2]));

    assert!(check_before_command(&buffer, A, Some(strategies[1])).is_some());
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
fn blocked_libtest_filter_does_not_spend_a_changed_compiler_strategy() {
    let buffer = buffer();
    let command = "cargo test --locked --offline --lib parser::accepts_header";
    let test_failure = "test parser::accepts_header ... FAILED";
    let compiler_error =
        "error[E0600]: cannot apply unary operator\n --> src/parser.rs:9:3\n  |\n9 | !header";
    let old_strategy = "inspect the original compiler boundary";
    let changed_strategy = "derive the repair from the exact compiler diagnostic";
    let old_digest = strategy_digest(old_strategy);
    let changed_digest = strategy_digest(changed_strategy);
    for _ in 0..2 {
        record_failed_focused_test_with_strategy_digest(
            &buffer,
            command,
            test_failure,
            "",
            changed_digest,
        );
        record_failed_focused_test_with_strategy_digest(
            &buffer,
            command,
            compiler_error,
            "",
            old_digest,
        );
    }

    assert!(check_before_command(&buffer, command, Some(changed_strategy)).is_some());
    assert_eq!(
        buffer
            .lock()
            .unwrap()
            .compiler_failure
            .as_ref()
            .unwrap()
            .accepted_strategies,
        vec![old_digest.unwrap()]
    );

    buffer.lock().unwrap().failures.clear();
    assert!(check_before_command(&buffer, command, Some(changed_strategy)).is_none());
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
