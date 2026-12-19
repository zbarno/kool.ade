use std::collections::BTreeMap;
mod test_calls;

pub(crate) struct Checklist {
    pub(crate) items: Vec<u8>,
    pub(crate) required_sources: BTreeMap<u8, String>,
    pub(crate) required_tests: BTreeMap<u8, String>,
    pub(crate) required_test_calls: BTreeMap<u8, Vec<String>>,
}

/// Optional syntax is standalone `repair-checklist` plus contiguous `item-1`..`item-N`
/// tokens (2 <= N <= 12), read only from the latest validated direction's text.
/// Source-change markers are validated here so authorization and request
/// construction apply the same syntax rules.
pub(crate) fn parse(
    direction: Option<&crate::core::planning_work::TaskDecisionRecordV1>,
    latest_decision_uid: Option<&str>,
) -> anyhow::Result<Option<Checklist>> {
    let Some(direction) = direction else {
        return Ok(None);
    };
    direction.validate()?;
    anyhow::ensure!(
        direction.status == crate::core::planning_work::TaskDecisionStatusV1::Active,
        "Checklist direction is not active"
    );
    anyhow::ensure!(
        Some(direction.decision_uid.as_str()) == latest_decision_uid,
        "Checklist direction is not the latest validated decision"
    );
    parse_text(&direction.text)
}

/// Validates opt-in source-change syntax before its raw direction is persisted
/// or used to authorize a repair. Historical directions without these markers
/// remain readable.
pub(crate) fn preflight_source_change_markers(text: &str) -> anyhow::Result<()> {
    if !has_item_level_markers(text) {
        return Ok(());
    }
    parse_text(text).map(|_| ())
}

pub(crate) fn has_item_level_markers(text: &str) -> bool {
    text.split_whitespace().any(|token| {
        token.starts_with("require-source-change")
            || is_singular_test_marker(token)
            || token.starts_with("require-test-calls")
    })
}

fn is_singular_test_marker(token: &str) -> bool {
    token.starts_with("require-new-rust-test") && !token.starts_with("require-new-rust-tests")
}

fn parse_text(text: &str) -> anyhow::Result<Option<Checklist>> {
    let tokens = text.split_whitespace().collect::<Vec<_>>();
    let triggers = tokens
        .iter()
        .enumerate()
        .filter_map(|(index, token)| (*token == "repair-checklist").then_some(index))
        .collect::<Vec<_>>();
    if triggers.is_empty() {
        anyhow::ensure!(
            !has_item_level_markers(text),
            "Item-level repair markers require a repair-checklist"
        );
        return Ok(None);
    }
    anyhow::ensure!(
        triggers.len() == 1,
        "Use repair-checklist exactly once in the latest direction"
    );
    let trigger = triggers[0];
    anyhow::ensure!(
        !tokens[..trigger].iter().any(|token| {
            token.starts_with("require-source-change")
                || is_singular_test_marker(token)
                || token.starts_with("require-test-calls")
        }),
        "Item-level repair markers must follow the repair-checklist"
    );
    let mut numbers = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        if token.starts_with("item-") {
            anyhow::ensure!(
                index > trigger,
                "Checklist item tokens must follow repair-checklist"
            );
            let suffix = token.strip_prefix("item-").unwrap_or_default();
            let number = suffix.parse::<u8>().map_err(|_| {
                anyhow::anyhow!(
                    "Invalid checklist item token; use canonical item-1 through item-12"
                )
            })?;
            anyhow::ensure!(
                suffix.bytes().all(|b| b.is_ascii_digit())
                    && (1..=12).contains(&number)
                    && suffix == number.to_string(),
                "Invalid checklist item token; use canonical standalone item-1 through item-12"
            );
            numbers.push(number);
        }
    }
    let ordered_numbers = numbers.clone();
    numbers.sort_unstable();
    anyhow::ensure!(
        (2..=12).contains(&numbers.len())
            && numbers
                .iter()
                .enumerate()
                .all(|(i, n)| *n as usize == i + 1),
        "repair-checklist requires unique contiguous standalone tokens item-1 through item-N, with N from 2 to 12"
    );
    let has_item_markers = has_item_level_markers(text);
    if has_item_markers {
        anyhow::ensure!(
            tokens.contains(&"require-new-rust-tests"),
            "Item-level repair markers require the exact require-new-rust-tests marker"
        );
        anyhow::ensure!(
            ordered_numbers == numbers,
            "Source-change markers require checklist items in canonical order"
        );
    }
    let mut active_item = None;
    let mut required_sources = BTreeMap::new();
    let mut required_tests = BTreeMap::new();
    let mut required_test_calls = BTreeMap::new();
    let mut distinct_tests = std::collections::BTreeSet::new();
    for token in tokens.iter().skip(trigger + 1) {
        if let Some(number) = numbers
            .iter()
            .copied()
            .find(|number| *token == format!("item-{number}"))
        {
            active_item = Some(number);
            continue;
        }
        if token.starts_with("require-source-change") {
            let Some(path) = token.strip_prefix("require-source-change=") else {
                anyhow::bail!(
                    "Invalid source-change marker; use require-source-change=src/path.rs"
                );
            };
            let Some(number) = active_item else {
                anyhow::bail!("Source-change marker must follow its checklist item marker");
            };
            anyhow::ensure!(
                safe_required_source_path(path),
                "Invalid required production source path"
            );
            anyhow::ensure!(
                required_sources.insert(number, path.to_owned()).is_none(),
                "Checklist item has duplicate source-change markers"
            );
            continue;
        }
        if is_singular_test_marker(token) {
            let Some(test) = token.strip_prefix("require-new-rust-test=") else {
                anyhow::bail!("Invalid test marker; use require-new-rust-test=rust_identifier");
            };
            let Some(number) = active_item else {
                anyhow::bail!("Test marker must follow its checklist item marker");
            };
            anyhow::ensure!(
                rust_identifier(test),
                "Invalid required Rust test identifier"
            );
            anyhow::ensure!(
                required_tests.insert(number, test.to_owned()).is_none(),
                "Checklist item has duplicate required test markers"
            );
            anyhow::ensure!(
                distinct_tests.insert(test.to_owned()),
                "Required Rust test names must be distinct across checklist items"
            );
        }
        if token.starts_with("require-test-calls") {
            let Some(calls) = token.strip_prefix("require-test-calls=") else {
                anyhow::bail!(
                    "Invalid required test calls marker; use require-test-calls=call_one,call_two"
                );
            };
            let Some(number) = active_item else {
                anyhow::bail!("Required test calls marker must follow its checklist item marker");
            };
            let names = test_calls::parse(calls).ok_or_else(|| {
                anyhow::anyhow!(
                    "Invalid required test calls; use one to eight distinct Rust identifiers"
                )
            })?;
            anyhow::ensure!(
                required_test_calls.insert(number, names).is_none(),
                "Checklist item has duplicate required test calls markers"
            );
        }
    }
    Ok(Some(Checklist {
        items: numbers,
        required_sources,
        required_tests,
        required_test_calls,
    }))
}

pub(crate) fn items(
    direction: Option<&crate::core::planning_work::TaskDecisionRecordV1>,
    latest_decision_uid: Option<&str>,
) -> anyhow::Result<Option<Vec<u8>>> {
    Ok(parse(direction, latest_decision_uid)?.map(|checklist| checklist.items))
}

pub(crate) fn safe_required_source_path(path: &str) -> bool {
    if path.len() > 192
        || !path.starts_with("src/")
        || !path.ends_with(".rs")
        || path.contains('\\')
        || !path
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'/' | b'.'))
    {
        return false;
    }
    path.split('/').all(|component| {
        if component.is_empty() || component == "." || component == ".." {
            return false;
        }
        let lower = component.to_ascii_lowercase();
        let stem = lower.strip_suffix(".rs").unwrap_or(&lower);
        !component.starts_with('.')
            && !component.contains("..")
            && !matches!(stem, "test" | "tests" | "fixture" | "fixtures")
            && ![
                "test_",
                "tests_",
                "fixture_",
                "fixtures_",
                "test-",
                "tests-",
                "fixture-",
                "fixtures-",
            ]
            .iter()
            .any(|prefix| stem.starts_with(prefix))
            && [
                "_test",
                "_tests",
                "_test_support",
                "_tests_support",
                "-test",
                "-tests",
                "-test-support",
                "-tests-support",
                "_fixture",
                "_fixtures",
                "-fixture",
                "-fixtures",
            ]
            .iter()
            .all(|suffix| !stem.ends_with(suffix))
    })
}

pub(crate) fn rust_identifier(name: &str) -> bool {
    if name == "_" || name.len() > 256 {
        return false;
    }
    let mut characters = name.chars();
    characters
        .next()
        .is_some_and(|first| first == '_' || first.is_ascii_alphabetic())
        && characters.all(|character| character == '_' || character.is_ascii_alphanumeric())
}

pub(crate) fn test_leaf(name: &str) -> Option<&str> {
    let mut parts = name.split("::");
    let first = parts.next()?;
    let last = name.rsplit("::").next()?;
    (parts.all(rust_identifier) && rust_identifier(first) && rust_identifier(last)).then_some(last)
}

pub(crate) fn required_test_name_matches(required: &str, reported: &str) -> bool {
    test_leaf(reported) == Some(required)
}

pub(crate) fn requires_new_rust_tests(
    direction: Option<&crate::core::planning_work::TaskDecisionRecordV1>,
) -> bool {
    direction.is_some_and(|direction| {
        direction
            .text
            .split_whitespace()
            .any(|token| token == "require-new-rust-tests")
    })
}

#[cfg(test)]
#[path = "repair_checklist/tests.rs"]
pub(crate) mod tests;
