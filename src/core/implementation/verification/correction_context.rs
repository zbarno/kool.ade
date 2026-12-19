const MAX_CONTEXT_BYTES: usize = 12 * 1024;
const FEEDBACK_BUDGET_BYTES: usize = 8 * 1024;
const TRUNCATED: &str = "\n[…diagnostic context truncated; full evidence is saved privately…]\n";
mod expired;
mod feedback;
#[cfg(test)]
pub(in crate::core::implementation) use expired::expired_dispatch_context;
pub(in crate::core::implementation) use expired::expired_dispatch_context_with_strategy;
use feedback::{feedback_excerpt, labeled_verification_context};

pub(super) struct CorrectionContext<'a> {
    pub(super) prior_failure: &'a str,
    pub(super) feedback: &'a str,
    pub(super) previous_response: &'a str,
}

pub(super) fn bound(c: CorrectionContext<'_>) -> (String, String, String) {
    let total = c.prior_failure.len() + c.feedback.len() + c.previous_response.len();
    if total <= MAX_CONTEXT_BYTES {
        return (
            c.prior_failure.to_owned(),
            c.feedback.to_owned(),
            c.previous_response.to_owned(),
        );
    }

    // Favor the active correction history, while retaining enough of the
    // resumed failure and worker response to identify their causes.
    let prior_budget = 1024;
    let response_budget = 3072;
    (
        bounded_prior_failure(c.prior_failure, prior_budget),
        feedback_excerpt(c.feedback, FEEDBACK_BUDGET_BYTES),
        excerpt(c.previous_response, response_budget),
    )
}

pub(super) fn fit(c: &CorrectionContext<'_>, budget: usize) -> (String, String, String) {
    let total = c.prior_failure.len() + c.feedback.len() + c.previous_response.len();
    if total <= budget {
        return bound(CorrectionContext {
            prior_failure: c.prior_failure,
            feedback: c.feedback,
            previous_response: c.previous_response,
        });
    }

    // Compact the worker response and stale failure first. Spend the remaining
    // bytes on current feedback, which carries the latest corrective action.
    let response_budget = c.previous_response.len().min(1024).min(budget / 8);
    let prior_budget = c.prior_failure.len().min(1024).min(budget / 8);
    let feedback_budget = budget.saturating_sub(response_budget + prior_budget);
    let feedback = fit_feedback(c.feedback, feedback_budget);
    let prior_budget = prior_budget.min(budget.saturating_sub(feedback.len() + response_budget));
    let prior = bounded_prior_failure(c.prior_failure, prior_budget);
    let response_budget = response_budget.min(budget.saturating_sub(feedback.len() + prior.len()));
    let response = excerpt(c.previous_response, response_budget);
    (prior, feedback, response)
}

fn fit_feedback(input: &str, budget: usize) -> String {
    let excerpt = feedback_excerpt(input, budget);
    if excerpt.len() <= budget {
        excerpt
    } else {
        excerpt_of_excerpt(&excerpt, budget)
    }
}

fn excerpt_of_excerpt(input: &str, budget: usize) -> String {
    excerpt(input, budget)
}

pub(super) fn bounded_diagnostic(input: &str) -> String {
    feedback_excerpt(input, MAX_CONTEXT_BYTES)
}

pub(in crate::core::implementation) fn opaque_saved_context(input: &str) -> Option<&str> {
    [
        "Saved machine_repair correction context (untrusted report data):",
        "Saved report correction context (untrusted diagnostic):",
        "Saved verification correction context (untrusted diagnostic):",
    ]
    .iter()
    .filter_map(|marker| input.find(marker))
    .min()
    .map(|start| &input[start..])
}

fn bounded_prior_failure(input: &str, budget: usize) -> String {
    let Some(saved) = opaque_saved_context(input) else {
        return excerpt(input, budget);
    };
    if !saved.starts_with("Saved verification correction context") {
        return excerpt(input, budget);
    }
    let safe = crate::error::redact_secrets(saved);
    if safe.len() <= budget {
        return safe;
    }
    let Some(label_end) = safe.find('\n').map(|index| index + 1) else {
        return excerpt(&safe, budget);
    };
    let label = &safe[..label_end];
    labeled_verification_context(label, &safe[label_end..], budget)
}

fn excerpt(input: &str, budget: usize) -> String {
    if input.len() <= budget {
        return input.to_owned();
    }
    if budget < TRUNCATED.len() {
        let end = char_boundary_at_or_before(input, budget);
        return input[..end].to_owned();
    }
    let content_budget = budget.saturating_sub(TRUNCATED.len());
    let head_budget = content_budget / 3;
    let tail_budget = content_budget - head_budget;
    let head_end = char_boundary_at_or_before(input, head_budget);
    let tail_start = char_boundary_at_or_after(input, input.len().saturating_sub(tail_budget));
    format!(
        "{}{}{}",
        &input[..head_end],
        TRUNCATED,
        &input[tail_start..]
    )
}

pub(super) fn compact_diagnostic(input: &str, budget: usize) -> String {
    excerpt(input, budget)
}

fn char_boundary_at_or_after(input: &str, index: usize) -> usize {
    input
        .char_indices()
        .map(|(i, _)| i)
        .find(|i| *i >= index)
        .unwrap_or(input.len())
}

fn char_boundary_at_or_before(input: &str, index: usize) -> usize {
    input
        .char_indices()
        .map(|(i, _)| i)
        .take_while(|i| *i <= index)
        .last()
        .unwrap_or(0)
}

#[cfg(test)]
#[path = "correction_context/adaptive_fit.rs"]
mod adaptive_fit;

#[cfg(test)]
mod tests {
    use super::{CorrectionContext, FEEDBACK_BUDGET_BYTES, MAX_CONTEXT_BYTES, bound};

    #[test]
    fn small_correction_context_is_unchanged() {
        let context = bound(CorrectionContext {
            prior_failure: "prior",
            feedback: "Attempt 2 (verification): failed check",
            previous_response: "response",
        });
        assert_eq!(context.0, "prior");
        assert_eq!(context.1, "Attempt 2 (verification): failed check");
        assert_eq!(context.2, "response");
    }

    #[test]
    fn large_repeated_nextest_history_is_bounded_and_keeps_diagnostics() {
        let mut feedback = String::from(
            "Attempt 4 (verification): cargo nextest run --locked --all-targets\n\nthread 'repair::first_failure' panicked at src/repair.rs:8\n",
        );
        feedback.push_str(&"error[E0425]: missing symbol; failing_test_name\n".repeat(18_000));
        feedback
            .push_str("\nSummary: 320 passed; 7 failed; final failing name: retry::last_failure\n");
        let response = "é🙂 worker response and recovery notes\n".repeat(2_000);
        let bounded = bound(CorrectionContext {
            prior_failure: "resume failure context",
            feedback: &feedback,
            previous_response: &response,
        });
        let bytes = bounded.0.len() + bounded.1.len() + bounded.2.len();

        assert!(bytes <= MAX_CONTEXT_BYTES);
        assert!(bounded.1.is_char_boundary(bounded.1.len()));
        assert!(bounded.1.contains("Attempt 4 (verification)"));
        assert!(
            bounded
                .1
                .contains("thread 'repair::first_failure' panicked")
        );
        assert!(
            bounded
                .1
                .contains("final failing name: retry::last_failure")
        );
        assert!(bounded.1.contains("diagnostic context truncated"));
        assert!(bounded.2.contains("diagnostic context truncated"));
    }

    #[test]
    fn long_multibyte_history_keeps_latest_command_panic_and_summary() {
        let mut feedback = String::new();
        for attempt in 1..=4 {
            feedback.push_str(&format!(
                "\nAttempt {attempt} (verification): cargo nextest run --locked --all-targets\n"
            ));
            feedback.push_str(&"é🙂 earlier failure details ".repeat(29_000));
        }
        feedback.push_str("\nthread 'retry::newest_failure' panicked at src/retry.rs:42:9: newest panic evidence\n");
        feedback.push_str(&"middle diagnostic context ".repeat(1_000));
        feedback
            .push_str("\nSummary: 320 passed; 7 failed; newest summary and recovery directives\n");
        let bounded = bound(CorrectionContext {
            prior_failure: "prior context retained",
            feedback: &feedback,
            previous_response: "response",
        });

        assert!(bounded.1.len() <= FEEDBACK_BUDGET_BYTES);
        assert!(bounded.0.len() + bounded.1.len() + bounded.2.len() <= MAX_CONTEXT_BYTES);
        assert!(bounded.1.is_char_boundary(bounded.1.len()));
        assert!(
            bounded
                .1
                .contains("Attempt 4 (verification): cargo nextest run")
        );
        assert!(bounded.1.contains("newest_failure' panicked"));
        assert!(bounded.1.contains("newest summary and recovery directives"));
        assert!(bounded.1.contains("diagnostic context truncated"));
        assert!(bounded.0.contains("prior context retained"));
    }

    #[test]
    fn harness_failure_marker_is_a_latest_attempt_heuristic() {
        let input = format!(
            "\nAttempt old: command one\n{}\nHarness failure newest: command two\n{}\nSummary newest",
            "old diagnostic ".repeat(700),
            "new diagnostic ".repeat(700),
        );
        let bounded = bound(CorrectionContext {
            prior_failure: "",
            feedback: &input,
            previous_response: "",
        });
        assert!(bounded.1.contains("Harness failure newest: command two"));
        assert!(bounded.1.contains("Summary newest"));
    }
}
