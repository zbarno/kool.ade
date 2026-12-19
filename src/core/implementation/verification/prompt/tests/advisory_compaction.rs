use super::{Context, build, history_section, implementation_state};
use std::path::Path;

#[test]
fn advisory_checks_are_removed_before_status_or_failure_context_is_compacted() {
    let mut state = implementation_state("synthetic-task", "AC-1: preserve approved behavior");
    state.approved_product_context = Some(String::new());
    let base = build(Context {
        state: &state,
        status: "STATUS_RETAINED",
        log: "LOG_RETAINED",
        specification: "Approved synthetic specification.",
        history_evidence: "synthetic complete history",
        user_context: None,
        prior_failure: "OLDER_FAILURE_RETAINED",
        feedback: "LATEST_FEEDBACK_RETAINED",
        previous_response: "OLDER_RESPONSE_RETAINED",
        successful_checks: Vec::new(),
        dir: Path::new("/tmp/synthetic-task"),
        stamp: 21,
    })
    .0;
    state.approved_product_context = Some("P".repeat(60_000 - base.len()));
    let checks = (0..8)
        .map(|index| format!("synthetic-check-{index}-{}", "x".repeat(900)))
        .collect();

    let (prompt, _) = build(Context {
        state: &state,
        status: "STATUS_RETAINED",
        log: "LOG_RETAINED",
        specification: "Approved synthetic specification.",
        history_evidence: "synthetic complete history",
        user_context: None,
        prior_failure: "OLDER_FAILURE_RETAINED",
        feedback: "LATEST_FEEDBACK_RETAINED",
        previous_response: "OLDER_RESPONSE_RETAINED",
        successful_checks: checks,
        dir: Path::new("/tmp/synthetic-task"),
        stamp: 22,
    });

    assert!(prompt.len() <= crate::harness::prompt_catalog::MAX_EVIDENCE_BYTES);
    assert!(prompt.contains("STATUS_RETAINED"));
    assert!(prompt.contains("LOG_RETAINED"));
    assert!(prompt.contains("OLDER_FAILURE_RETAINED"));
    assert!(prompt.contains("LATEST_FEEDBACK_RETAINED"));
    assert!(prompt.contains("OLDER_RESPONSE_RETAINED"));
    assert!(!prompt.contains("HISTORICAL ADVISORY CHECK EVIDENCE"));
    assert!(!prompt.contains("synthetic-check-0"));

    let partial_history = history_section(
        "reachable files: src/lib.rs\n[…diagnostic context truncated; full evidence is saved privately…]\nlatest commit: synthetic",
    );
    assert!(partial_history.contains("partial history; omitted facts are not inline"));
    assert!(partial_history.contains("Treat omitted facts as unknown"));
    assert!(!partial_history.contains("all history facts are inline below"));
}
