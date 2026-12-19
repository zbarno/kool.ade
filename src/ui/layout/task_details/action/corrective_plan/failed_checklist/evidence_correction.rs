use super::*;

pub(super) fn build_instructions(
    checklist: &crate::ui::task_detail::FailedChecklistView,
    replacements: &[String],
) -> Result<Vec<String>, &'static str> {
    if !valid_binding(checklist) || replacements.len() != checklist.items.len() {
        return Err("invalid evidence-correction binding");
    }
    if checklist.items.iter().any(|item| {
        item.finding_ids.is_empty()
            && item.instruction.split_whitespace().any(|token| {
                token
                    .strip_prefix("require-new-rust-test=")
                    .is_some_and(|name| !name.is_empty())
            })
    }) {
        return Err("passed items with fixed Rust test names cannot be evidence-corrected");
    }
    let mut revised = Vec::with_capacity(checklist.items.len());
    let mut marker_text = String::from("require-new-rust-tests repair-checklist");
    let mut test_names = std::collections::HashSet::new();
    let prior_test_names = checklist
        .items
        .iter()
        .flat_map(|item| item.instruction.split_whitespace())
        .filter_map(|token| token.strip_prefix("require-new-rust-test="))
        .collect::<std::collections::HashSet<_>>();
    for (index, (item, replacement)) in checklist.items.iter().zip(replacements).enumerate() {
        marker_text.push_str(&format!(" item-{}", index + 1));
        if item.finding_ids.is_empty() {
            revised.push(item.instruction.clone());
            continue;
        }
        let replacement = replacement.trim();
        if replacement.is_empty() || replacement.len() > 2048 {
            return Err("each failed item needs complete replacement instructions");
        }
        let tokens = replacement.split_whitespace().collect::<Vec<_>>();
        let sources = tokens
            .iter()
            .filter_map(|token| token.strip_prefix("require-source-change"))
            .collect::<Vec<_>>();
        let tests = tokens
            .iter()
            .filter_map(|token| token.strip_prefix("require-new-rust-test="))
            .collect::<Vec<_>>();
        let calls = tokens
            .iter()
            .filter_map(|token| token.strip_prefix("require-test-calls"))
            .collect::<Vec<_>>();
        let source_path = sources.first().and_then(|source| source.strip_prefix('='));
        if sources.len() != 1 || tests.len() != 1 || calls.len() != 1 {
            return Err(
                "each failed item needs exactly one source, fresh test, and test-calls marker",
            );
        }
        if source_path
            .filter(|path| {
                crate::core::implementation::repair_checklist::safe_required_source_path(path)
            })
            .is_none()
        {
            return Err("each failed item needs one valid production source path");
        }
        let prior_sources = item
            .instruction
            .split_whitespace()
            .filter_map(|token| token.strip_prefix("require-source-change="))
            .collect::<Vec<_>>();
        if !prior_sources.is_empty()
            && (prior_sources.len() != 1 || source_path != prior_sources.first().copied())
        {
            return Err("each failed item must retain its previously required source path");
        }
        let test_name = tests[0];
        if !crate::core::implementation::repair_checklist::rust_identifier(test_name)
            || !test_names.insert(test_name)
            || prior_test_names.contains(test_name)
        {
            return Err(
                "fresh Rust test names must be valid, unique, and unused by the prior checklist",
            );
        }
        let Some(call_names) = calls[0].strip_prefix('=') else {
            return Err("each failed item needs test-call identifiers");
        };
        let identifiers = call_names.split(',').collect::<Vec<_>>();
        let unique_identifiers = identifiers.iter().collect::<std::collections::HashSet<_>>();
        if identifiers.len() < 2
            || unique_identifiers.len() != identifiers.len()
            || identifiers
                .iter()
                .any(|name| !crate::core::implementation::repair_checklist::rust_identifier(name))
        {
            return Err("test-call marker needs at least two comma-separated Rust identifiers");
        }
        marker_text.push_str(&format!(" {replacement}"));
        revised.push(replacement.to_owned());
    }
    if revised.first().is_none_or(|first| {
        !first
            .split_whitespace()
            .any(|token| token == "require-new-rust-tests")
    }) || revised
        .iter()
        .flat_map(|instruction| instruction.split_whitespace())
        .filter(|token| *token == "require-new-rust-tests")
        .count()
        != 1
    {
        return Err("the complete direction needs one required-new-tests marker in item one");
    }
    crate::core::implementation::repair_checklist::preflight_source_change_markers(&marker_text)
        .map_err(|_| "failed-item source-change and test markers are invalid")?;
    crate::core::lifecycle::CorrectivePlanItemV1::direction_text(&revised)
        .map_err(|_| "corrected checklist instructions are invalid")?;
    Ok(revised)
}
