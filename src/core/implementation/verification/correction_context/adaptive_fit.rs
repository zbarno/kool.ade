use super::{CorrectionContext, fit};

#[test]
fn adaptive_fit_keeps_latest_diagnostic_and_control_context_within_budget() {
    let mut feedback = String::from(
        "Attempt 4 (verification): cargo nextest run --locked --all-targets\nthread 'retry::latest_failure' panicked at src/retry.rs:42:9\n",
    );
    feedback.push_str(&"middle diagnostic output ".repeat(20_000));
    feedback.push_str("\nSummary: latest failure needs a focused repair and rerun.\n");
    let response = "previous response and recovery notes ".repeat(2_000);
    let bounded = fit(
        &CorrectionContext {
            prior_failure: "resume failure context",
            feedback: &feedback,
            previous_response: &response,
        },
        4 * 1024,
    );

    assert!(bounded.0.len() + bounded.1.len() + bounded.2.len() <= 4 * 1024);
    assert!(bounded.1.contains("Attempt 4 (verification)"));
    assert!(bounded.1.contains("latest_failure' panicked"));
    assert!(
        bounded
            .1
            .contains("latest failure needs a focused repair and rerun")
    );
    assert!(bounded.1.is_char_boundary(bounded.1.len()));
}
