pub(super) fn successful_rust_test_output(value: &serde_json::Value) -> Option<(&str, &str, bool)> {
    if !value.get("error")?.is_null() {
        return None;
    }
    let command = value.get("command")?.as_str()?;
    let output = value.get("output")?.as_str()?;
    let words = command.split_whitespace().collect::<Vec<_>>();
    if words.first().copied()? != "cargo" {
        return None;
    }
    let action_index = if words.get(1).is_some_and(|word| word.starts_with('+')) {
        2
    } else {
        1
    };
    let action = words.get(action_index).copied()?;
    let nextest = match action {
        "test" => false,
        "nextest" if words.get(action_index + 1) == Some(&"run") => true,
        _ => return None,
    };
    if words.iter().any(|word| {
        matches!(
            *word,
            "--doc" | "--no-run" | "--list" | "--ignored" | "--include-ignored"
        )
    }) || has_failed_test(output)
        || has_truncation_marker(output)
        || !successful_summary(output, nextest)
    {
        return None;
    }
    Some((command, output, nextest))
}

fn successful_summary(output: &str, nextest: bool) -> bool {
    let meaningful_lines = output
        .lines()
        .filter(|line| !line.trim().is_empty() && !is_cargo_test_trailer(line))
        .collect::<Vec<_>>();
    let Some(summary_line) = meaningful_lines.last().copied() else {
        return false;
    };
    if nextest {
        return (|| {
            let Some(summary) = summary_line.trim().strip_prefix("Summary ") else {
                return false;
            };
            let Some(run) = count_before(summary, " tests run:")
                .or_else(|| count_before(summary, " test run:"))
            else {
                return false;
            };
            let Some(passed) = count_before(summary, " passed") else {
                return false;
            };
            let Some(skipped) = count_before(summary, " skipped") else {
                return false;
            };
            let failed = count_before(summary, " failed").unwrap_or_default();
            run > 0 && passed == run && skipped <= run && failed == 0
        })();
    }
    let summaries = output
        .lines()
        .filter_map(|line| line.trim().strip_prefix("test result: ok."))
        .collect::<Vec<_>>();
    !summaries.is_empty()
        && summary_line.trim().starts_with("test result: ok.")
        && summaries
            .iter()
            .all(|summary| count_before(summary, " failed") == Some(0))
        && summaries
            .iter()
            .any(|summary| count_before(summary, " passed").is_some_and(|passed| passed > 0))
}

fn is_cargo_test_trailer(line: &str) -> bool {
    let line = line.trim();
    if line.starts_with("Finished `test` profile ") {
        return true;
    }
    line.strip_prefix("Running unittests ")
        .is_some_and(|rest| rest.contains(" (") && rest.ends_with(')'))
}

fn count_before(text: &str, label: &str) -> Option<usize> {
    text.split_once(label)?
        .0
        .split_whitespace()
        .last()?
        .parse()
        .ok()
}

fn has_failed_test(output: &str) -> bool {
    output.lines().any(|line| {
        let line = line.trim();
        (line.starts_with("test ") && line.ends_with(" FAILED")) || line.starts_with("FAIL ")
    })
}

fn has_truncation_marker(output: &str) -> bool {
    output.contains("[…truncated…]")
        || output.contains("[earlier verification output omitted]")
        || output.contains("diagnostic context truncated")
}

pub(super) fn output_proves_test(output: &str, nextest: bool, cited_name: &str) -> bool {
    let Some(cited_leaf) = crate::core::implementation::repair_checklist::test_leaf(cited_name)
    else {
        return false;
    };
    let matched = output
        .lines()
        .filter(|line| {
            let tokens = line.split_whitespace().collect::<Vec<_>>();
            let executed_name = if nextest {
                nextest_test_row(&tokens)
            } else {
                (tokens.len() == 4
                    && tokens[0] == "test"
                    && tokens[2] == "..."
                    && tokens[3] == "ok")
                    .then(|| tokens[1])
            };
            executed_name.is_some_and(|executed_name| {
                if cited_name.contains("::") {
                    executed_name == cited_name
                } else {
                    crate::core::implementation::repair_checklist::test_leaf(executed_name)
                        == Some(cited_leaf)
                }
            })
        })
        .count();
    matched == 1
}

#[cfg(test)]
#[path = "output/tests.rs"]
mod tests;

fn nextest_test_row<'a>(tokens: &[&'a str]) -> Option<&'a str> {
    if tokens.first() != Some(&"PASS") {
        return None;
    }
    let progress_index = tokens.iter().enumerate().find_map(|(index, token)| {
        ((token.starts_with('(') && token.ends_with(')') && token.contains('/'))
            || (*token == "("
                && tokens
                    .get(index + 1)
                    .is_some_and(|next| next.ends_with(')') && next.contains('/'))))
        .then_some(index)
    })?;
    let progress = if tokens[progress_index] == "(" {
        let next = tokens.get(progress_index + 1)?;
        format!("({next}")
    } else {
        tokens[progress_index].to_string()
    };
    let (completed, total) = progress.as_str().trim_matches(['(', ')']).split_once('/')?;
    if completed
        .parse::<usize>()
        .ok()
        .is_none_or(|count| count == 0)
        || total.parse::<usize>().ok().is_none_or(|count| count == 0)
    {
        return None;
    }
    tokens.last().copied()
}
