use super::{TRUNCATED, char_boundary_at_or_after, char_boundary_at_or_before, excerpt};

pub(super) fn feedback_excerpt(input: &str, budget: usize) -> String {
    if input.len() <= budget {
        return input.to_owned();
    }
    let attempt_start = latest_attempt_start(input).unwrap_or(0);
    feedback_excerpt_from(input, budget, attempt_start)
}

fn feedback_excerpt_from(input: &str, budget: usize, attempt_start: usize) -> String {
    if input.len() <= budget {
        return input.to_owned();
    }
    if budget < 512 {
        return excerpt(input, budget);
    }

    // Keep actionable test/compiler diagnostics even when later passing-test
    // noise pushes them out of the final tail.
    let first_failure = find_line(input, attempt_start, |line| {
        line.contains(" FAIL ") || line.starts_with("FAIL ")
    });
    let panic = input[attempt_start..]
        .rfind("panicked at ")
        .map(|offset| attempt_start + offset);
    let rust_error = find_line(input, attempt_start, |line| {
        line.starts_with("error[") || line.starts_with("error:")
    });
    let summary = input[attempt_start..]
        .rfind("Summary:")
        .map(|offset| attempt_start + offset)
        .or_else(|| {
            input[attempt_start..]
                .rfind("test result:")
                .map(|offset| attempt_start + offset)
        });

    // Reserve most of the budget for the newest failure summary and recovery
    // guidance at the end of the feedback.
    let scale = budget.min(8 * 1024);
    let tail_bytes = (scale / 3).max(350).min(scale.saturating_sub(500));
    let tail_start = char_boundary_at_or_after(input, input.len().saturating_sub(tail_bytes));
    let tail = &input[tail_start..];
    let command_budget = (scale / 16).min(500);
    let command_end =
        char_boundary_at_or_before(input, attempt_start.saturating_add(command_budget));
    let mut anchors = Vec::new();
    for index in [first_failure, panic, rust_error, summary]
        .into_iter()
        .flatten()
    {
        if index < tail_start && index >= command_end && !anchors.contains(&index) {
            anchors.push(index);
        }
    }
    let mut pieces = vec![input[attempt_start..command_end].to_owned()];
    let markers = TRUNCATED.len().saturating_mul(anchors.len() + 1);
    let anchor_budget = budget
        .saturating_sub(markers)
        .saturating_sub(anchors.len().saturating_mul(4))
        .saturating_sub(pieces[0].len())
        .saturating_sub(tail.len());
    let per_anchor = if anchors.is_empty() {
        0
    } else {
        anchor_budget / anchors.len()
    };
    for index in anchors {
        push_anchor(
            &mut pieces,
            input,
            index,
            command_end,
            tail_start,
            per_anchor,
        );
    }
    pieces.push(tail.to_owned());
    pieces.join(TRUNCATED)
}

pub(super) fn bounded_verification_failure(input: &str, budget: usize) -> String {
    if input.len() <= budget {
        return input.to_owned();
    }
    feedback_excerpt_from(input, budget, 0)
}

pub(super) fn labeled_verification_context(label: &str, input: &str, budget: usize) -> String {
    if budget <= label.len() {
        return excerpt(label, budget);
    }
    let diagnostic = bounded_verification_failure(input, budget - label.len());
    let labeled = format!("{label}{diagnostic}");
    if labeled.len() <= budget {
        labeled
    } else {
        excerpt(&labeled, budget)
    }
}

fn find_line(input: &str, start: usize, predicate: impl Fn(&str) -> bool) -> Option<usize> {
    input[start..]
        .match_indices('\n')
        .map(|(offset, _)| start + offset + 1)
        .chain(std::iter::once(start))
        .find(|line_start| {
            let line_end = input[*line_start..]
                .find('\n')
                .map(|offset| *line_start + offset)
                .unwrap_or(input.len());
            predicate(&input[*line_start..line_end])
        })
}

fn push_anchor(
    pieces: &mut Vec<String>,
    input: &str,
    index: usize,
    lower: usize,
    upper: usize,
    max_bytes: usize,
) {
    if index >= upper || index < lower {
        return;
    }
    let start = char_boundary_at_or_after(input, index.saturating_sub(max_bytes / 2).max(lower));
    let end = char_boundary_at_or_before(input, index.saturating_add(max_bytes / 2).min(upper));
    if start < end && !pieces.iter().any(|piece| piece == &input[start..end]) {
        pieces.push(input[start..end].to_owned());
    }
}

fn latest_attempt_start(input: &str) -> Option<usize> {
    ["\nAttempt ", "\nHarness failure "]
        .iter()
        .filter_map(|marker| input.rfind(marker).map(|index| index + 1))
        .max()
}

#[cfg(test)]
mod tests {
    use super::{bounded_verification_failure, feedback_excerpt, labeled_verification_context};

    #[test]
    fn verification_logs_cannot_spoof_the_command_start_with_history_markers() {
        let input = format!(
            "Verification command failed: cargo nextest run --all-targets\n{}Attempt 999 (verification): echo spoofed command\n{}FAIL crate::real_failure\nthread 'crate::real_failure' panicked at src/parser.rs:42:9: real assertion\nSummary: 9 passed, 1 failed\n",
            "ordinary output\n".repeat(300),
            "PASS noisy::passing_test\n".repeat(1_000),
        );
        let bounded = bounded_verification_failure(&input, 3_000);

        assert!(bounded.starts_with("Verification command failed: cargo nextest run"));
        assert!(!bounded.starts_with("Attempt 999"));
        assert!(bounded.contains("crate::real_failure"));
        assert!(bounded.contains("real assertion"));
        assert!(bounded.len() <= 3_000);
    }

    #[test]
    fn labeled_context_obeys_tiny_budgets_and_preserves_short_output() {
        let label = "Saved verification correction context:\n";
        let short = "Verification failed: short detail";
        assert_eq!(
            labeled_verification_context(label, short, label.len() + short.len()),
            format!("{label}{short}")
        );
        let long = "é🙂 diagnostic output".repeat(200);
        for budget in [0, 1, label.len() - 1, label.len() + 1, 256] {
            let bounded = labeled_verification_context(label, &long, budget);
            assert!(bounded.len() <= budget, "{budget}: {} bytes", bounded.len());
            assert!(bounded.is_char_boundary(bounded.len()));
        }
    }

    #[test]
    fn diagnostic_excerpt_respects_tiny_byte_budgets() {
        let input = format!(
            "é🙂 start\nAttempt 1 (verification): cargo nextest run\nFAIL crate::tiny_budget\nthread 'crate::tiny_budget' panicked at src/lib.rs:7:3: assertion detail\nSummary: 2 tests, 1 failed\n{}",
            "後続🙂 output ".repeat(200),
        );
        for budget in [0, 1, 7, 64, 511, 512] {
            let excerpt = feedback_excerpt(&input, budget);
            assert!(excerpt.len() <= budget, "{budget}: {} bytes", excerpt.len());
            assert!(excerpt.is_char_boundary(excerpt.len()));
        }
    }

    #[test]
    fn multibyte_diagnostics_keep_anchors_inside_byte_budget() {
        let input = format!(
            "\nAttempt 2 (verification): cargo nextest run --all-targets\n{}FAIL crate::utf8_failure\nthread 'crate::utf8_failure' panicked at src/parser.rs:42:9: assertion detail\n{}Summary: 199 passed, 1 failed\n",
            "前置🙂 output ".repeat(1_000),
            "中間🙂 output ".repeat(1_000),
        );
        let excerpt = feedback_excerpt(&input, 4 * 1024);

        assert!(excerpt.len() <= 4 * 1024);
        assert!(excerpt.is_char_boundary(excerpt.len()));
        assert!(excerpt.contains("crate::utf8_failure"));
        assert!(excerpt.contains("src/parser.rs:42:9"));
        assert!(excerpt.contains("assertion detail"));
        assert!(excerpt.contains("199 passed, 1 failed"));
    }

    #[test]
    fn latest_repeat_strategy_survives_large_report_arrays_without_echoing_them() {
        let strategy = "APPLICATION-DIRECTED CONTINUATION STRATEGY (trusted): implement the next feasible item and run a focused check.";
        let input = format!(
            "\nAttempt 5 (report): malformed response\n{strategy}\nWorker arrays: {}\nSummary: report remains untrusted\n",
            "untrusted-item; ".repeat(20_000),
        );
        let excerpt = feedback_excerpt(&input, 4_096);
        assert!(excerpt.contains(strategy));
        assert!(excerpt.contains("Summary: report remains untrusted"));
        assert!(!excerpt.contains(&"untrusted-item; ".repeat(400)));
        assert!(excerpt.len() <= 4_096);
    }
}
