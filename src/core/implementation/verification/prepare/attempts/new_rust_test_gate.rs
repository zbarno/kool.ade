use super::*;
mod attach;
mod output;
pub(in crate::core::implementation::verification::prepare) use attach::attach_verified_commands;
use sha2::{Digest, Sha256};

#[derive(Debug, Clone)]
pub(in crate::core::implementation::verification::prepare) struct Citation {
    item: usize,
    marker: String,
    test: String,
    reported_test: String,
    changed_path: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::core::implementation::verification::prepare) struct VerifiedTestCommand {
    marker: String,
    test: String,
    reported_test: String,
    changed_path: String,
    command_sha256: String,
}

pub(in crate::core::implementation::verification::prepare) fn validate_before_checks(
    report: &Report,
    repair: &crate::core::implementation::ManagerRepairContextV1,
    direction: Option<&crate::core::planning_work::TaskDecisionRecordV1>,
    latest_decision_uid: Option<&str>,
    repo: &Path,
    runner: &Runner,
) -> anyhow::Result<Option<Vec<Citation>>> {
    if repair.is_runtime_qa() {
        if direction.is_some_and(|direction| {
            crate::core::implementation::repair_checklist::has_item_level_markers(&direction.text)
        }) {
            anyhow::bail!(
                "{}",
                super::verify::ChecklistMarkerRejection(
                    "Item-level repair checklist markers are unsupported for Runtime QA repairs."
                        .into()
                )
            );
        }
        return Ok(None);
    }
    if let Some(direction) = direction {
        crate::core::implementation::repair_checklist::preflight_source_change_markers(
            &direction.text,
        )
        .map_err(|error| {
            anyhow::Error::new(super::verify::ChecklistMarkerRejection(format!(
                "Checklist source-change evidence rejected: {error:#}. Correct the direction before verification."
            )))
        })?;
    }
    if !crate::core::implementation::repair_checklist::requires_new_rust_tests(direction) {
        return Ok(None);
    }
    let Some(checklist) =
        crate::core::implementation::repair_checklist::parse(direction, latest_decision_uid)?
    else {
        return Ok(None);
    };
    let items = checklist.items;
    let required_tests = checklist.required_tests;
    if report
        .acceptance_criteria
        .iter()
        .any(|criterion| has_reserved_command_binding(&criterion.evidence))
    {
        anyhow::bail!(
            "{}",
            checklist_feedback(&[
                "acceptance evidence contains an application-reserved command binding".into(),
            ])
        );
    }
    if let Some(error) = super::verify::validate_opt_in_checklist(
        report,
        repair,
        direction,
        latest_decision_uid,
        repo,
        runner,
    )? {
        return Err(error.into());
    }
    if repair.reviewed_head_sha.is_empty() {
        return Ok(None);
    }
    let decision_uid = latest_decision_uid.unwrap_or_default();
    let valid_markers = items
        .iter()
        .map(|number| format!("direction_item={decision_uid}/{number}"))
        .collect::<std::collections::HashSet<_>>();
    let mut counts = std::collections::BTreeMap::<u8, usize>::new();
    let mut citations = Vec::new();
    let mut issues = Vec::new();

    for criterion in &report.acceptance_criteria {
        let tokens = criterion.evidence.split_whitespace().collect::<Vec<_>>();
        let Some(marker) = leading_checklist_marker(&criterion.evidence) else {
            continue;
        };
        if !valid_markers.contains(marker) {
            issues.push(
                "acceptance evidence contains a fake or out-of-scope direction_item marker"
                    .to_owned(),
            );
            continue;
        }
        let item = marker
            .rsplit_once('/')
            .and_then(|(_, number)| number.parse::<u8>().ok())
            .unwrap_or_default();
        *counts.entry(item).or_default() += 1;
        if tokens
            .iter()
            .skip(1)
            .any(|token| token.starts_with("direction_item=") || token.starts_with("work_id="))
        {
            issues.push(format!("item {item} stacks checklist markers"));
            continue;
        }
        let Some(fields) =
            crate::core::implementation::repair_checklist::report_citation_fields(&tokens)
        else {
            issues.push(format!(
                "item {item} has malformed path or test citation fields"
            ));
            continue;
        };
        let paths = fields
            .iter()
            .filter(|(_, key, _)| *key == "changed-path")
            .map(|(_, _, value)| *value)
            .collect::<Vec<_>>();
        let tests = fields
            .iter()
            .filter(|(_, key, _)| *key == "new-test")
            .map(|(_, _, value)| *value)
            .collect::<Vec<_>>();
        if paths.len() != 1 || tests.len() != 1 {
            issues.push(format!(
                "item {item} needs exactly one changed-path= and one new-test= token"
            ));
            continue;
        }
        let prose = tokens
            .iter()
            .skip(1)
            .take_while(|token| !token.starts_with("work_id="))
            .enumerate()
            .filter(|(offset, _)| !fields.iter().any(|(index, _, _)| index == &(*offset + 1)))
            .map(|(_, token)| token);
        let prose_chars = prose
            .flat_map(|token| token.chars())
            .filter(|character| character.is_alphanumeric())
            .count();
        if prose_chars < 12 {
            issues.push(format!("item {item} needs substantive item-specific evidence besides its path and test fields"));
            continue;
        }
        if !safe_rust_path(paths[0]) {
            issues.push(format!(
                "item {item} has an invalid changed path or Rust test name"
            ));
            continue;
        }
        let Some(reported_test) =
            crate::core::implementation::repair_checklist::reported_test_name(tests[0])
        else {
            issues.push(format!(
                "item {item} has an invalid changed path or Rust test name"
            ));
            continue;
        };
        if required_tests.get(&item).is_some_and(|required| {
            !crate::core::implementation::repair_checklist::required_test_name_matches(
                required,
                reported_test,
            )
        }) {
            issues.push(format!(
                "item {item} must cite its exact required test name `{}`",
                required_tests[&item]
            ));
            continue;
        }
        let Some(test) = crate::core::implementation::repair_checklist::test_leaf(reported_test)
        else {
            issues.push(format!(
                "item {item} has an invalid changed path or Rust test name"
            ));
            continue;
        };
        citations.push(Citation {
            item: usize::from(item),
            marker: marker.to_owned(),
            test: test.to_owned(),
            reported_test: reported_test.to_owned(),
            changed_path: paths[0].to_owned(),
        });
    }
    for number in &items {
        match counts.get(number).copied().unwrap_or_default() {
            0 => issues.push(format!("item {number} is missing its evidence row")),
            1 => {}
            _ => issues.push(format!("item {number} has duplicate evidence rows")),
        }
    }
    if !issues.is_empty() {
        anyhow::bail!("{}", checklist_feedback(&issues));
    }
    Ok(Some(citations))
}

fn has_reserved_command_binding(evidence: &str) -> bool {
    evidence
        .split_ascii_whitespace()
        .any(|token| token.starts_with("new-test-command-sha256="))
}

pub(in crate::core::implementation::verification::prepare) fn validate_after_checks(
    citations: Option<&[Citation]>,
    evidence: &[serde_json::Value],
) -> anyhow::Result<Option<Vec<VerifiedTestCommand>>> {
    let Some(citations) = citations else {
        return Ok(None);
    };
    let successful_runs = evidence
        .iter()
        .filter_map(output::successful_rust_test_output)
        .collect::<Vec<_>>();
    let mut bindings = Vec::with_capacity(citations.len());
    let missing = citations
        .iter()
        .filter_map(|citation| {
            let command = successful_runs
                .iter()
                .filter(|(command, captured_output, nextest)| {
                    output::output_proves_test(captured_output, *nextest, &citation.reported_test)
                        && !command.trim().is_empty()
                })
                .map(|(command, _, _)| *command)
                .next();
            let Some(command) = command else {
                return Some(format!("item {} (`{}`)", citation.item, citation.test));
            };
            bindings.push(VerifiedTestCommand {
                marker: citation.marker.clone(),
                test: citation.test.clone(),
                reported_test: citation.reported_test.clone(),
                changed_path: citation.changed_path.clone(),
                command_sha256: format!("{:x}", Sha256::digest(command.as_bytes())),
            });
            None
        })
        .collect::<Vec<_>>();
    if !missing.is_empty() {
        anyhow::bail!(
            "{}",
            checklist_feedback(&[format!(
                "successful application-captured Cargo libtest or Nextest output has no unique real passing command for {}",
                missing.join(", ")
            )])
        );
    }
    Ok(Some(bindings))
}

fn checklist_feedback(issues: &[String]) -> String {
    format!(
        "Opt-in new Rust test checklist evidence rejected: {}. For each required item, use one acceptance evidence row beginning with its exact direction_item=<decision-uuid>/<number> marker, add substantive prose, and include exactly one changed-path=src/file.rs and new-test=rust_test_name. After implementation, verify that exact new test with a successful application-captured Cargo libtest or Nextest run containing its real passing test row. Correct evidence or test coverage before verification; do not rerun unchanged suites solely to fix formatting.",
        issues.join("; ")
    )
}

fn leading_checklist_marker(evidence: &str) -> Option<&str> {
    evidence
        .split_whitespace()
        .next()
        .filter(|token| token.starts_with("direction_item="))
}

fn safe_rust_path(path: &str) -> bool {
    path.starts_with("src/")
        && path.ends_with(".rs")
        && !path.contains('\\')
        && path
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
        && Path::new(path)
            .components()
            .all(|component| matches!(component, std::path::Component::Normal(_)))
}

#[cfg(test)]
#[path = "new_rust_test_gate_tests.rs"]
mod tests;
