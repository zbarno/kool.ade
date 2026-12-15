const MAX_CONTEXT_BYTES: usize = 12 * 1024;
const FEEDBACK_BUDGET_BYTES: usize = 8 * 1024;
const TRUNCATED: &str = "\n[…diagnostic context truncated; full evidence is saved privately…]\n";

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
        excerpt(c.prior_failure, prior_budget),
        feedback_excerpt(c.feedback, FEEDBACK_BUDGET_BYTES),
        excerpt(c.previous_response, response_budget),
    )
}

pub(super) fn bounded_diagnostic(input: &str) -> String {
    excerpt(input, MAX_CONTEXT_BYTES)
}

pub(in crate::core::implementation) fn expired_dispatch_context(
    latest_correction: Option<(&'static str, &str)>,
    machine_repair: &str,
    keep_machine_repair: bool,
    prior_failure: &str,
    expiry_message: &str,
) -> Option<String> {
    let context_budget = 3_000usize.saturating_sub(expiry_message.chars().count() + 2);
    let latest = latest_correction
        .map(|(_, correction)| correction.trim())
        .unwrap_or_default();
    let machine_repair = if keep_machine_repair {
        machine_repair.trim()
    } else {
        ""
    };
    if latest.is_empty() && machine_repair.is_empty() {
        return opaque_saved_context(prior_failure).map(|saved| {
            let safe = crate::error::redact_secrets(saved);
            crate::core::context_build::clip(&safe, context_budget)
        });
    }
    // Redact before clipping. Reserve the larger share for machine repair so a
    // long report/verification failure cannot crowd out its actionable work.
    Some(if machine_repair.is_empty() {
        let labeled = format!(
            "Saved {} correction context (untrusted diagnostic):\n{latest}",
            latest_correction.unwrap().0
        );
        let safe = crate::error::redact_secrets(&labeled);
        crate::core::context_build::clip(&safe, context_budget)
    } else {
        let machine_labeled = format!(
            "Saved machine_repair correction context (untrusted report data):\n{machine_repair}"
        );
        let machine_safe = crate::error::redact_secrets(&machine_labeled);
        let machine = crate::core::context_build::clip(&machine_safe, context_budget.min(2_300));
        let report = if latest.is_empty() {
            String::new()
        } else {
            let report_labeled = format!(
                "\n\nSaved {} correction context (untrusted diagnostic):\n{latest}",
                latest_correction.unwrap().0
            );
            let report_safe = crate::error::redact_secrets(&report_labeled);
            let report_budget = context_budget
                .saturating_sub(machine.chars().count() + 2)
                .min(650);
            if report_budget > 20 {
                crate::core::context_build::clip(&report_safe, report_budget)
            } else {
                String::new()
            }
        };
        format!("{machine}{report}")
    })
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

fn excerpt(input: &str, budget: usize) -> String {
    if input.len() <= budget {
        return input.to_owned();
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

fn feedback_excerpt(input: &str, budget: usize) -> String {
    if input.len() <= budget {
        return input.to_owned();
    }

    let Some(attempt_start) = latest_attempt_start(input) else {
        return excerpt(input, budget);
    };
    let marker_line_end = input[attempt_start..]
        .find('\n')
        .map(|offset| attempt_start + offset)
        .unwrap_or(input.len());
    let command_line_start = marker_line_end.saturating_add(1).min(input.len());
    let command_end = input[command_line_start..]
        .find('\n')
        .map(|offset| command_line_start + offset)
        .unwrap_or(input.len())
        .min(attempt_start.saturating_add(500))
        .min(input.len());
    let command_end = char_boundary_at_or_before(input, command_end);
    let command = &input[attempt_start..command_end];

    // Keep a panic from the current attempt when it is outside the final tail.
    let panic = input[attempt_start..]
        .rfind("panicked")
        .map(|offset| attempt_start + offset)
        .or_else(|| {
            input[attempt_start..]
                .rfind("panic")
                .map(|offset| attempt_start + offset)
        });
    let panic_excerpt = panic.map(|index| {
        let start = char_boundary_at_or_before(input, index.saturating_sub(900)).max(command_end);
        let end = char_boundary_at_or_after(input, (index + 1100).min(input.len()));
        (start, end)
    });

    // Reserve most of the budget for the newest failure summary and recovery
    // guidance at the end of the feedback.
    let tail_start = char_boundary_at_or_after(input, input.len().saturating_sub(4600));
    let tail = &input[tail_start..];
    let mut pieces = vec![command.to_owned()];
    if let Some((start, end)) = panic_excerpt
        && end <= tail_start
        && start < end
    {
        pieces.push(input[start..end].to_owned());
    }
    pieces.push(tail.to_owned());

    let content_budget = budget.saturating_sub(TRUNCATED.len() * (pieces.len() - 1));
    while pieces.iter().map(String::len).sum::<usize>() > content_budget {
        // The command prefix and final tail are fixed priorities. Shrink only
        // the middle panic excerpt if unusual text makes the selection too big.
        if pieces.len() > 2 {
            pieces.remove(1);
        } else {
            return excerpt(input, budget);
        }
    }
    pieces.join(TRUNCATED)
}

fn latest_attempt_start(input: &str) -> Option<usize> {
    ["\nAttempt ", "\nHarness failure "]
        .iter()
        .filter_map(|marker| input.rfind(marker).map(|index| index + 1))
        .max()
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
