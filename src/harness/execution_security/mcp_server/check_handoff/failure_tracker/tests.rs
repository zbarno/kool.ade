use super::super::HandoffState;
use super::libtest_output::safe_test_name;
use super::*;

fn buffer() -> Handoff {
    std::sync::Arc::new(std::sync::Mutex::new(HandoffState::default()))
}

fn segmented_filter(total_len: usize) -> String {
    let prefix = "module::nested::";
    let mut identifier = "case_alpha_beta".repeat((total_len - prefix.len()) / 15 + 1);
    identifier.truncate(total_len - prefix.len() - 1);
    format!("{prefix}{identifier}z")
}

const A: &str = "cargo test --locked --offline --lib parser::accepts_header";
const B: &str = "cargo +1.98.1 test --locked --offline --lib parser::accepts_header_and_body";

#[test]
fn repeated_failures_across_overlapping_filters_block_the_next_run() {
    let buffer = buffer();
    let output = "test parser::accepts_header_and_body ... FAILED";
    assert!(record_failed_focused_test(&buffer, A, output, "test result: FAILED").is_none());
    assert!(record_failed_focused_test(&buffer, B, output, "").is_some());
    let blocked = check_before_command(&buffer, A, None).unwrap();
    assert!(blocked.contains("Inspect the relevant source boundary"));
    assert!(blocked.contains("not a test result"));
}

#[test]
fn changed_strategy_resets_only_the_intersecting_case_without_retaining_raw_output() {
    let buffer = buffer();
    let output = "test parser::accepts_header_and_body ... FAILED\nAuthorization: Bearer secret";
    record_failed_focused_test(&buffer, A, output, "");
    record_failed_focused_test(&buffer, B, output, "");
    let strategy = "derive values from protocol bounds";
    assert!(check_before_command(&buffer, A, Some(strategy)).is_none());
    record_failed_focused_test_with_strategy_digest(
        &buffer,
        A,
        output,
        "",
        strategy_digest(strategy),
    );
    let state = buffer.lock().unwrap();
    assert_eq!(state.failures.len(), 1);
    assert_eq!(state.failures[0].failures, 1);
    assert_eq!(
        state.failures[0].diagnostic_strategy,
        strategy_digest(strategy)
    );
    assert!(
        state
            .failures
            .iter()
            .all(|failure| !failure.name.contains("secret"))
    );
}

#[test]
fn unrelated_and_alternating_strategies_preserve_each_repeated_case() {
    let buffer = buffer();
    let a = "cargo test --locked --offline --lib parser::accepts_header";
    let b = "cargo test --locked --offline --lib serializer::writes_header";
    let a_failure = "test parser::accepts_header ... FAILED";
    let b_failure = "test serializer::writes_header ... FAILED";
    record_failed_focused_test(&buffer, a, a_failure, "");
    record_failed_focused_test(&buffer, a, a_failure, "");
    record_failed_focused_test(&buffer, b, b_failure, "");
    record_failed_focused_test(&buffer, b, b_failure, "");

    let strategy_b = "inspect serializer contract";
    let digest_b = strategy_digest(strategy_b);
    assert!(check_before_command(&buffer, b, Some(strategy_b)).is_none());
    record_failed_focused_test_with_strategy_digest(&buffer, b, b_failure, "", digest_b);
    assert!(check_before_command(&buffer, a, None).is_some());
    assert!(check_before_command(&buffer, b, Some(strategy_b)).is_none());
    record_failed_focused_test_with_strategy_digest(&buffer, b, b_failure, "", digest_b);
    assert!(check_before_command(&buffer, b, Some(strategy_b)).is_some());

    let strategy_a = "derive parser inputs";
    let digest_a = strategy_digest(strategy_a);
    assert!(check_before_command(&buffer, a, Some(strategy_a)).is_none());
    record_failed_focused_test_with_strategy_digest(&buffer, a, a_failure, "", digest_a);
    assert!(check_before_command(&buffer, a, Some(strategy_a)).is_none());
    record_failed_focused_test_with_strategy_digest(&buffer, a, a_failure, "", digest_a);
    assert!(check_before_command(&buffer, a, Some(strategy_a)).is_some());
}

#[test]
fn failed_case_remembers_strategy_across_alternating_unrelated_filters() {
    let buffer = buffer();
    let a = "cargo test --locked --offline --lib parser::accepts_header";
    let unrelated = "cargo test --locked --offline --lib serializer::writes_header";
    let output = "test parser::accepts_header ... FAILED";
    let strategy = "derive parser inputs from the contract";
    record_failed_focused_test(&buffer, a, output, "");
    record_failed_focused_test(&buffer, a, output, "");

    assert!(check_before_command(&buffer, a, Some(strategy)).is_none());
    assert!(check_before_command(&buffer, unrelated, Some("inspect serializer inputs")).is_none());
    let digest = strategy_digest(strategy);
    record_failed_focused_test_with_strategy_digest(&buffer, a, output, "", digest);
    record_failed_focused_test_with_strategy_digest(&buffer, a, output, "", digest);
    assert!(check_before_command(&buffer, a, Some(strategy)).is_some());
}

#[test]
fn unchanged_strategy_does_not_unblock_a_repeated_failure() {
    let buffer = buffer();
    let strategy = "derive inputs from boundary contract";
    let output = "test parser::accepts_header_and_body ... FAILED";
    let digest = strategy_digest(strategy);
    assert!(check_before_command(&buffer, A, Some(strategy)).is_none());
    record_failed_focused_test_with_strategy_digest(&buffer, A, output, "", digest);
    record_failed_focused_test(&buffer, B, output, "");
    assert!(check_before_command(&buffer, A, Some(strategy)).is_some());
}

#[test]
fn allowed_strategy_is_remembered_even_when_no_matching_test_is_reported() {
    let buffer = buffer();
    let strategy = "inspect the parser boundary and choose representative cases";
    let output = "test parser::accepts_header ... FAILED";
    record_failed_focused_test(&buffer, A, output, "");
    record_failed_focused_test(&buffer, A, output, "");

    assert!(check_before_command(&buffer, A, Some(strategy)).is_none());
    assert!(check_before_command(&buffer, A, Some(strategy)).is_some());
    assert_eq!(buffer.lock().unwrap().failures[0].failures, 2);
}

#[test]
fn long_exact_filter_tracks_broad_failures_requires_new_strategy_and_keeps_success_handoff_narrow()
{
    let buffer = buffer();
    let name = segmented_filter(106);
    assert_eq!(name.len(), 106);
    let broad = "cargo test --locked --offline --lib module::nested";
    let exact = format!("cargo test --locked --offline --lib {name}");
    let output = format!("test {name} ... FAILED");

    assert!(record_failed_focused_test(&buffer, broad, &output, "").is_none());
    let repeated = record_failed_focused_test(&buffer, &exact, &output, "").unwrap();
    assert!(repeated.contains("verify that the intended edits actually applied"));
    let deferred = check_before_command(&buffer, &exact, None).unwrap();
    assert!(deferred.contains("Inspect the failure"));
    assert!(deferred.contains("verify that the intended edits actually applied"));
    assert!(deferred.contains("After changing the source, run a successful standalone"));
    assert!(deferred.contains("`cargo check --locked --offline --tests`"));
    assert!(deferred.contains("immediately issue exactly one focused test retry"));
    assert!(deferred.contains("exact filter from the most recent failed focused test command"));
    assert!(deferred.contains("Do not narrow that filter"));
    assert!(deferred.contains("consumes the one-time retry opportunity without running a test"));
    assert!(deferred.contains("with no intervening command"));

    super::super::record_successful_focused_check(
        &buffer,
        &exact,
        &output.replace("FAILED", "ok"),
        "",
    );
    assert!(buffer.lock().unwrap().commands.is_empty());
    assert!(check_before_command(&buffer, &exact, None).is_none());
    assert!(record_failed_focused_test(&buffer, &exact, &output, "").is_none());
    assert!(check_before_command(&buffer, &exact, None).is_none());
    assert!(record_failed_focused_test(&buffer, &exact, &output, "").is_some());
    assert!(
        check_before_command(&buffer, &exact, Some("derive fixture from public contract"))
            .is_none()
    );
}

#[test]
fn long_filter_tracker_preserves_length_grammar_and_secret_boundaries() {
    let prefix = "cargo test --locked --offline --lib ";
    let valid_106 = format!("{prefix}{}", segmented_filter(106));
    let valid_160 = format!("{prefix}{}", segmented_filter(160));
    let valid_161 = format!("{prefix}{}", segmented_filter(161));
    assert!(tracked_test_filter(&valid_106).is_some());
    assert!(tracked_test_filter(&valid_160).is_some());
    assert!(tracked_test_filter(&valid_161).is_none());
    assert!(super::super::focused_test_filter(&valid_106).is_none());
    assert!(tracked_test_filter(&format!("{prefix}module::ghp_tokenvalue")).is_none());
    assert!(tracked_test_filter(&format!("{prefix}module::safe;touch")).is_none());
}

#[test]
fn successful_narrow_source_inspection_unblocks_but_shell_composition_does_not() {
    let buffer = buffer();
    let output = "test parser::accepts_header_and_body ... FAILED";
    record_failed_focused_test(&buffer, A, output, "");
    record_failed_focused_test(&buffer, B, output, "");
    record_successful_source_inspection(&buffer, "cat src/parser.rs; touch /tmp/x");
    assert!(check_before_command(&buffer, A, None).is_some());
    record_successful_source_inspection(&buffer, "sed -n '1,30p' src/parser.rs");
    assert!(check_before_command(&buffer, A, None).is_none());
}

#[test]
fn only_observed_matching_test_passes_clear_failures() {
    let buffer = buffer();
    let command = "cargo test --locked --offline --lib parser::accepts";
    let failures = "test parser::accepts_header ... FAILED\ntest parser::accepts_opaque ... FAILED";
    record_failed_focused_test(&buffer, command, failures, "");
    record_failed_focused_test(&buffer, command, failures, "");

    super::super::record_successful_focused_check(
        &buffer,
        command,
        "test parser::accepts_header ... ok\ntest result: ok. 1 passed; 0 failed",
        "",
    );
    assert!(
        check_before_command(
            &buffer,
            "cargo test --locked --offline --lib parser::accepts_header",
            None
        )
        .is_none()
    );
    assert!(
        check_before_command(
            &buffer,
            "cargo test --locked --offline --lib parser::accepts_opaque",
            None
        )
        .is_some()
    );

    super::super::record_successful_focused_check(
        &buffer,
        "cargo test --locked --offline --lib parser::accepts_opaque",
        "test result: ok. 0 passed; 0 failed",
        "",
    );
    super::super::record_successful_focused_check(
        &buffer,
        "cargo check --locked --offline --tests",
        "",
        "",
    );
    assert!(
        check_before_command(
            &buffer,
            "cargo test --locked --offline --lib parser::accepts_opaque",
            None
        )
        .is_some()
    );
}

#[test]
fn malformed_or_unrelated_records_do_not_count_and_successful_runs_are_not_failures() {
    assert!(!safe_test_name(
        "parser::case_ghp_abcdefghijklmnopqrstuvwxyz"
    ));
    assert!(!safe_test_name(
        "parser::case_github_pat_abcdefghijklmnopqrstuvwxyz0123456789"
    ));
    let buffer = buffer();
    for output in [
        "Authorization: Bearer secret",
        "test parser::bad-name ... FAILED",
        "test parser::not_failed ... FAILED extra",
        "test parser::case_ghp_tokenvalue ... FAILED",
        "test parser::case_github_pat_tokenvalue ... FAILED",
    ] {
        assert!(record_failed_focused_test(&buffer, A, output, "").is_none());
    }
    assert!(
        record_failed_focused_test(
            &buffer,
            "cargo test --offline",
            "test parser::x ... FAILED",
            ""
        )
        .is_none()
    );
    assert!(check_before_command(&buffer, A, None).is_none());
}

#[path = "tests/compiler.rs"]
mod compiler;

#[path = "tests/strategy.rs"]
mod strategy;

#[path = "tests/retryguard.rs"]
mod retryguard;

#[path = "tests/reconcile.rs"]
mod reconcile;
