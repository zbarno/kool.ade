use super::super::*;

const COMMAND: &str = "cargo test --locked --offline --lib parser::accepts_header";
const FAILURE: &str = "test parser::accepts_header ... FAILED";

fn record(buffer: &Handoff, digest: [u8; 32], sequence: u64, session: &str) {
    record_failed_focused_test_with_source_for_session(
        buffer,
        COMMAND,
        FAILURE,
        "",
        FailureEvidence::validated(None, digest, sequence, session),
    );
}

#[test]
fn changed_source_check_grants_one_atomic_retry_and_cannot_rearm() {
    let buffer = super::buffer();
    buffer.lock().unwrap().active_bridge_session_id = Some("session".into());
    let previous = [1; 32];
    let changed = [2; 32];
    record(&buffer, previous, 1, "session");
    record(&buffer, previous, 2, "session");

    arm_changed_source_retry_for_session(&buffer, previous, 3, "session");
    assert!(check_before_command(&buffer, COMMAND, None).is_some());
    arm_changed_source_retry_for_session(&buffer, changed, 4, "session");
    assert!(check_before_command_for_session(&buffer, COMMAND, None, Some("session")).is_none());
    assert_eq!(
        buffer.lock().unwrap().failures[0].spent_digest,
        Some(changed)
    );

    record(&buffer, changed, 5, "session");
    arm_changed_source_retry_for_session(&buffer, [3; 32], 6, "session");
    assert!(check_before_command(&buffer, COMMAND, None).is_some());
}

#[test]
fn every_intersecting_repeated_case_must_have_changed_source_evidence() {
    let buffer = super::buffer();
    buffer.lock().unwrap().active_bridge_session_id = Some("session".into());
    let broad = "cargo test --locked --offline --lib parser::accepts";
    let both = "test parser::accepts_header ... FAILED\ntest parser::accepts_body ... FAILED";
    record_failed_focused_test_with_source_for_session(
        &buffer,
        broad,
        both,
        "",
        FailureEvidence::validated(None, [1; 32], 1, "session"),
    );
    record_failed_focused_test_with_source_for_session(
        &buffer,
        "cargo test --locked --offline --lib parser::accepts_header",
        "test parser::accepts_header ... FAILED",
        "",
        FailureEvidence::validated(None, [1; 32], 2, "session"),
    );
    record_failed_focused_test(
        &buffer,
        "cargo test --locked --offline --lib parser::accepts_body",
        "test parser::accepts_body ... FAILED",
        "",
    );
    arm_changed_source_retry_for_session(&buffer, [2; 32], 3, "session");
    assert!(check_before_command(&buffer, broad, None).is_some());
}

#[test]
fn an_unvalidated_failure_still_defers_but_cannot_complete_the_retry_proof() {
    let buffer = super::buffer();
    buffer.lock().unwrap().active_bridge_session_id = Some("session".into());
    record(&buffer, [1; 32], 10, "session");
    record_failed_focused_test(&buffer, COMMAND, FAILURE, "");

    arm_changed_source_retry_for_session(&buffer, [2; 32], 11, "session");
    assert!(check_before_command_for_session(&buffer, COMMAND, None, Some("session")).is_some());
}

#[test]
fn changed_source_retry_is_bound_to_the_live_session_and_allows_its_matching_retry() {
    let buffer = super::buffer();
    buffer.lock().unwrap().active_bridge_session_id = Some("session-a".into());
    let previous = [4; 32];
    let changed = [5; 32];
    for sequence in [1, 2] {
        record_failed_focused_test_with_source_for_session(
            &buffer,
            COMMAND,
            FAILURE,
            "",
            FailureEvidence::validated(None, previous, sequence, "session-a"),
        );
    }
    arm_changed_source_retry_for_session(&buffer, changed, 3, "session-a");
    assert!(check_before_command_for_session(&buffer, COMMAND, None, Some("session-a")).is_none());

    let other = super::buffer();
    other.lock().unwrap().active_bridge_session_id = Some("session-b".into());
    for sequence in [100, 101] {
        record_failed_focused_test_with_source_for_session(
            &other,
            COMMAND,
            FAILURE,
            "",
            FailureEvidence::validated(None, previous, sequence, "session-a"),
        );
    }
    arm_changed_source_retry_for_session(&other, changed, 1000, "session-b");
    assert!(check_before_command_for_session(&other, COMMAND, None, Some("session-b")).is_none());
}

#[test]
fn narrower_filter_consumes_retry_without_running_a_test() {
    let buffer = super::buffer();
    buffer.lock().unwrap().active_bridge_session_id = Some("session".into());
    let broad = "cargo test --locked --offline --lib parser::accepts";
    let narrow = "cargo test --locked --offline --lib parser::accepts_header";
    let failure = "test parser::accepts_header ... FAILED";
    for sequence in [1, 2] {
        record_failed_focused_test_with_source_for_session(
            &buffer,
            broad,
            failure,
            "",
            FailureEvidence::validated(None, [1; 32], sequence, "session"),
        );
    }
    arm_changed_source_retry_for_session(&buffer, [2; 32], 3, "session");

    let deferred = check_before_command_for_session(&buffer, narrow, None, Some("session"))
        .expect("narrower filter must be deferred");
    assert!(deferred.contains("exact filter from the most recent failed focused test command"));
    assert!(deferred.contains("a narrower filter consumes the one-time retry opportunity"));
    assert!(deferred.contains("without running a test and is deferred"));
    assert!(buffer.lock().unwrap().failures[0].retry_spent);

    assert!(check_before_command_for_session(&buffer, broad, None, Some("session")).is_some());
}

#[test]
fn stale_bridge_cannot_expire_or_clear_the_active_sessions_retry_evidence() {
    let buffer = super::buffer();
    buffer.lock().unwrap().active_bridge_session_id = Some("session-b".into());
    record(&buffer, [4; 32], 1, "session-b");
    record(&buffer, [4; 32], 2, "session-b");
    arm_changed_source_retry_for_session(&buffer, [5; 32], 3, "session-b");

    super::super::expire_retry_window_for_session(&buffer, None, "session-a");
    assert!(check_before_command_for_session(&buffer, COMMAND, None, Some("session-b")).is_none());
    assert!(check_before_command_for_session(&buffer, COMMAND, None, Some("session-b")).is_some());
}

#[test]
fn stale_source_inspection_cannot_clear_active_session_failures() {
    let buffer = super::buffer();
    buffer.lock().unwrap().active_bridge_session_id = Some("session-b".into());
    record(&buffer, [4; 32], 1, "session-b");
    record(&buffer, [4; 32], 2, "session-b");

    super::super::source_inspection::record_successful_for_session(
        &buffer,
        "cat src/parser.rs",
        "session-a",
    );
    assert!(check_before_command_for_session(&buffer, COMMAND, None, Some("session-b")).is_some());
}

#[test]
fn an_intervening_command_expires_the_retry_without_allowing_rearm() {
    let buffer = super::buffer();
    buffer.lock().unwrap().active_bridge_session_id = Some("session".into());
    let broad = "cargo test --locked --offline --lib parser::accepts";
    for sequence in [1, 2] {
        record_failed_focused_test_with_source_for_session(
            &buffer,
            broad,
            FAILURE,
            "",
            FailureEvidence::validated(None, [7; 32], sequence, "session"),
        );
    }
    arm_changed_source_retry_for_session(&buffer, [8; 32], 3, "session");
    expire_retry_window(&buffer, Some(COMMAND));
    arm_changed_source_retry_for_session(&buffer, [8; 32], 4, "session");
    assert!(check_before_command_for_session(&buffer, COMMAND, None, Some("session")).is_some());
}
