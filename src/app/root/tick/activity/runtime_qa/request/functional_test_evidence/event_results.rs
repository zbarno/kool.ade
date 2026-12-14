use crate::execution::contract::{EventPageRequestV1, ExecutionEventKindV1, ExecutionLifecycleV1};

const MAX_EVENT_PAGES: u64 = 32;
const MAX_STDOUT_BYTES: usize = 2 * 1024 * 1024;
const MAX_NAMED_RESULTS: usize = 128;

pub(super) fn named_test_results(
    record: &crate::persistence::execution_records::ExecutionRecordV1,
) -> Result<Option<Vec<String>>, String> {
    let mut after = 0;
    let mut pages = 0;
    let mut output = Vec::new();
    let mut final_state = None;
    while after < record.event_cursor {
        if pages >= MAX_EVENT_PAGES {
            return Ok(None);
        }
        let events = crate::persistence::execution_records::load_events(
            &record.task_id,
            &record.execution_id,
            EventPageRequestV1::new(after, 256).map_err(|error| error.to_string())?,
        )?;
        if events.is_empty() {
            return Ok(None);
        }
        for event in &events {
            if event.execution_id != record.execution_id || event.sequence > record.event_cursor {
                return Ok(None);
            }
            match &event.event {
                ExecutionEventKindV1::Stdout { chunk } => {
                    if output.len().saturating_add(chunk.len()) > MAX_STDOUT_BYTES {
                        return Ok(None);
                    }
                    output.extend_from_slice(chunk.as_bytes());
                }
                ExecutionEventKindV1::Lifecycle { state } => final_state = Some(*state),
                _ => {}
            }
            after = event.sequence;
        }
        pages += 1;
    }
    if after != record.event_cursor || final_state != Some(ExecutionLifecycleV1::Succeeded) {
        return Ok(None);
    }
    let text = String::from_utf8_lossy(&output);
    named_test_results_from_output(&text)
}

pub(super) fn named_test_results_from_output(text: &str) -> Result<Option<Vec<String>>, String> {
    let mut results = Vec::new();
    let mut passed = 0_u64;
    let mut ignored = 0_u64;
    let mut summaries = Vec::new();
    for line in text.lines() {
        if line.starts_with("test result:") {
            let Some(summary) = parse_success_summary(line) else {
                return Ok(None);
            };
            summaries.push(summary);
            continue;
        }
        if !line.starts_with("test ") {
            continue;
        }
        let Some((name, status)) = parse_named_result(line) else {
            return Ok(None);
        };
        match status {
            "ok" => {
                passed += 1;
                if results.len() == MAX_NAMED_RESULTS {
                    continue;
                }
                let normalized = format!("test {name} ... ok");
                let redacted = crate::error::redact_secrets(&normalized);
                if redacted.is_empty() || redacted.len() > 512 {
                    return Ok(None);
                }
                results.push(redacted);
            }
            "ignored" => ignored += 1,
            _ => return Ok(None),
        }
    }
    if summaries.is_empty() {
        return Ok(None);
    }
    let totals = summaries
        .iter()
        .try_fold(TestSummary::default(), |total, next| {
            Some(TestSummary {
                passed: total.passed.checked_add(next.passed)?,
                failed: total.failed.checked_add(next.failed)?,
                ignored: total.ignored.checked_add(next.ignored)?,
            })
        });
    let Some(totals) = totals else {
        return Ok(None);
    };
    if totals.failed != 0
        || totals.passed != passed
        || totals.ignored != ignored
        || results.is_empty()
    {
        return Ok(None);
    }
    Ok((!results.is_empty()).then_some(results))
}

#[derive(Default)]
struct TestSummary {
    passed: u64,
    failed: u64,
    ignored: u64,
}

fn parse_success_summary(line: &str) -> Option<TestSummary> {
    let rest = line.strip_prefix("test result: ok. ")?;
    let (passed, rest) = take_count(rest, " passed; ")?;
    let (failed, rest) = take_count(rest, " failed; ")?;
    let (ignored, rest) = take_count(rest, " ignored; ")?;
    let (_, rest) = take_count(rest, " measured; ")?;
    let (_, rest) = take_count(rest, " filtered out")?;
    let valid_suffix = rest.is_empty()
        || rest
            .strip_prefix("; finished in ")
            .is_some_and(valid_duration);
    valid_suffix.then_some(TestSummary {
        passed,
        failed,
        ignored,
    })
}

fn take_count<'a>(input: &'a str, delimiter: &str) -> Option<(u64, &'a str)> {
    let (count, rest) = input.split_once(delimiter)?;
    if count.is_empty() || !count.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    Some((count.parse().ok()?, rest))
}

fn valid_duration(duration: &str) -> bool {
    let Some(seconds) = duration.strip_suffix('s') else {
        return false;
    };
    if let Some((whole, fraction)) = seconds.split_once('.') {
        !whole.is_empty()
            && !fraction.is_empty()
            && whole.bytes().all(|byte| byte.is_ascii_digit())
            && fraction.bytes().all(|byte| byte.is_ascii_digit())
    } else {
        !seconds.is_empty() && seconds.bytes().all(|byte| byte.is_ascii_digit())
    }
}

fn parse_named_result(line: &str) -> Option<(&str, &str)> {
    let rest = line.strip_prefix("test ")?;
    let (name, status) = rest.split_once(" ... ")?;
    if name.is_empty()
        || name.len() > 256
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b':' | b'-' | b'.'))
        || name.contains('/')
        || name.contains('\\')
        || line.chars().any(char::is_control)
        || !matches!(status, "ok" | "ignored")
        || line != format!("test {name} ... {status}")
    {
        return None;
    }
    Some((name, status))
}
