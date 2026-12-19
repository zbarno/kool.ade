use super::*;

#[test]
fn overlapping_changed_strategy_does_not_clear_an_unrelated_blocked_case() {
    let buffer = buffer();
    let first = "cargo test --locked --offline --lib parser::case_1";
    let second = "cargo test --locked --offline --lib parser::case_2";
    let broad = "cargo test --locked --offline --lib parser::case_";
    let failed_one = "test parser::case_1 ... FAILED";
    let failed_two = "test parser::case_2 ... FAILED";
    let strategy_a = strategy_digest("repair case one");
    let strategy_b = strategy_digest("repair case two");
    for _ in 0..2 {
        record_failed_focused_test_with_strategy_digest(&buffer, first, failed_one, "", strategy_a);
        record_failed_focused_test_with_strategy_digest(
            &buffer, second, failed_two, "", strategy_b,
        );
    }

    assert!(check_before_command(&buffer, broad, Some("repair case one")).is_some());
    assert!(check_before_command(&buffer, second, None).is_some());
}

#[test]
fn strategy_is_attributed_to_the_actual_outcome_not_overlapping_filter_history() {
    let buffer = buffer();
    let broad = "cargo test --locked --offline --lib parser::case_";
    let exact = "cargo test --locked --offline --lib parser::case_42";
    let output = "test parser::case_42 ... FAILED";
    let strategy_c = "repair the selected case from the current diagnostic";
    record_failed_focused_test_with_strategy_digest(
        &buffer,
        broad,
        output,
        "",
        strategy_digest("broad repair"),
    );
    record_failed_focused_test_with_strategy_digest(
        &buffer,
        exact,
        output,
        "",
        strategy_digest("exact repair"),
    );
    assert!(check_before_command(&buffer, broad, Some(strategy_c)).is_none());
    record_failed_focused_test_with_strategy_digest(
        &buffer,
        broad,
        output,
        "",
        strategy_digest(strategy_c),
    );

    let state = buffer.lock().unwrap();
    assert_eq!(
        state.failures[0].diagnostic_strategy,
        strategy_digest(strategy_c)
    );
    assert_eq!(state.failures[0].failures, 1);
}

#[test]
fn a_previously_admitted_strategy_cannot_be_replayed_after_an_intervening_strategy() {
    let buffer = buffer();
    let command = "cargo test --locked --offline --lib parser::accepts_header";
    let failed = "test parser::accepts_header ... FAILED";
    record_failed_focused_test(&buffer, command, failed, "");
    record_failed_focused_test(&buffer, command, failed, "");

    let strategy_a = "inspect parser boundary and derive representative input";
    let strategy_b = "trace header normalization before validation";
    assert!(check_before_command(&buffer, command, Some(strategy_a)).is_none());
    assert!(check_before_command(&buffer, command, Some(strategy_b)).is_none());
    assert!(check_before_command(&buffer, command, Some(strategy_a)).is_some());
}

#[test]
fn alternating_failed_strategies_are_blocked_but_current_strategy_keeps_one_retry() {
    let buffer = buffer();
    let command = "cargo test --locked --offline --lib parser::accepts_header";
    let failed = "test parser::accepts_header ... FAILED";
    let strategy_a = "derive parser inputs from the contract";
    let strategy_b = "trace header normalization before validation";
    let digest_a = strategy_digest(strategy_a);
    let digest_b = strategy_digest(strategy_b);

    record_failed_focused_test_with_strategy_digest(&buffer, command, failed, "", digest_a);
    record_failed_focused_test_with_strategy_digest(&buffer, command, failed, "", digest_a);
    assert!(check_before_command(&buffer, command, Some(strategy_b)).is_none());
    record_failed_focused_test_with_strategy_digest(&buffer, command, failed, "", digest_b);

    assert!(check_before_command(&buffer, command, Some(strategy_a)).is_some());
    assert!(check_before_command(&buffer, command, Some(strategy_b)).is_none());
}

#[test]
fn saturated_strategy_history_does_not_reset_a_single_failure() {
    let buffer = buffer();
    let command = "cargo test --locked --offline --lib parser::accepts_header";
    let failed = "test parser::accepts_header ... FAILED";
    let current = [1; 32];
    let unrecorded = [99; 32];
    record_failed_focused_test_with_strategy_digest(&buffer, command, failed, "", Some(current));
    {
        let mut state = buffer.lock().unwrap();
        let tracked = &mut state.failures[0];
        tracked.accepted_strategies = (1..=super::super::MAX_ACCEPTED_STRATEGIES)
            .map(|value| [value as u8; 32])
            .collect();
    }

    record_failed_focused_test_with_strategy_digest(&buffer, command, failed, "", Some(unrecorded));

    {
        let state = buffer.lock().unwrap();
        assert_eq!(state.failures[0].failures, 2);
        assert_eq!(state.failures[0].diagnostic_strategy, Some(current));
        assert!(!state.failures[0].accepted_strategies.contains(&unrecorded));
    }
    assert!(check_before_command(&buffer, command, Some("unrecorded strategy")).is_some());

    buffer.lock().unwrap().failures[0]
        .pending_strategies
        .push(unrecorded);
    record_failed_focused_test_with_strategy_digest(&buffer, command, failed, "", Some(unrecorded));
    let state = buffer.lock().unwrap();
    assert_eq!(state.failures[0].failures, 1);
    assert_eq!(state.failures[0].diagnostic_strategy, Some(unrecorded));
    assert!(!state.failures[0].pending_strategies.contains(&unrecorded));
}

#[test]
fn third_strategy_cannot_reopen_the_first_admitted_strategy() {
    let buffer = buffer();
    let command = "cargo test --locked --offline --lib parser::accepts_header";
    let failed = "test parser::accepts_header ... FAILED";
    let strategies = [
        "derive parser inputs from the contract",
        "trace header normalization before validation",
        "inspect the parser boundary from the diagnostic",
    ];
    let digest = |strategy| strategy_digest(strategy);

    record_failed_focused_test_with_strategy_digest(
        &buffer,
        command,
        failed,
        "",
        digest(strategies[0]),
    );
    record_failed_focused_test_with_strategy_digest(
        &buffer,
        command,
        failed,
        "",
        digest(strategies[0]),
    );
    assert!(check_before_command(&buffer, command, Some(strategies[1])).is_none());
    record_failed_focused_test_with_strategy_digest(
        &buffer,
        command,
        failed,
        "",
        digest(strategies[1]),
    );
    assert_eq!(buffer.lock().unwrap().failures[0].failures, 1);
    record_failed_focused_test_with_strategy_digest(
        &buffer,
        command,
        failed,
        "",
        digest(strategies[1]),
    );
    assert!(check_before_command(&buffer, command, Some(strategies[2])).is_none());
    record_failed_focused_test_with_strategy_digest(
        &buffer,
        command,
        failed,
        "",
        digest(strategies[2]),
    );

    assert!(check_before_command(&buffer, command, Some(strategies[1])).is_some());
}

#[test]
fn an_overlapping_blocked_case_does_not_spend_the_changed_strategy() {
    let buffer = buffer();
    let first = "cargo test --locked --offline --lib parser::case_1";
    let second = "cargo test --locked --offline --lib parser::case_2";
    let broad = "cargo test --locked --offline --lib parser::case_";
    let strategy = "derive parser cases from the boundary contract";
    let prior_strategy = "trace case one through its parser boundary";
    for _ in 0..2 {
        record_failed_focused_test_with_strategy_digest(
            &buffer,
            first,
            "test parser::case_1 ... FAILED",
            "",
            strategy_digest(prior_strategy),
        );
        record_failed_focused_test_with_strategy_digest(
            &buffer,
            second,
            "test parser::case_2 ... FAILED",
            "",
            strategy_digest(strategy),
        );
    }
    assert!(check_before_command(&buffer, broad, Some(strategy)).is_some());
    assert!(check_before_command(&buffer, first, Some(strategy)).is_none());
}
