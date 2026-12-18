use super::*;
mod output;
use sha2::{Digest, Sha256};

#[derive(Debug, Clone)]
pub(in crate::core::implementation::verification::prepare) struct Citation {
    item: usize,
    marker: String,
    test: String,
    changed_path: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::core::implementation::verification::prepare) struct VerifiedTestCommand {
    marker: String,
    test: String,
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
    if repair.is_runtime_qa()
        || !direction.is_some_and(|direction| {
            direction
                .text
                .split_whitespace()
                .any(|token| token == "require-new-rust-tests")
        })
    {
        return Ok(None);
    }
    let Some(items) =
        crate::core::implementation::repair_checklist::items(direction, latest_decision_uid)?
    else {
        return Ok(None);
    };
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
    if repair.reviewed_head_sha.is_empty() {
        return Ok(None);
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
        let paths = tokens
            .iter()
            .filter_map(|token| token.strip_prefix("changed-path="))
            .collect::<Vec<_>>();
        let tests = tokens
            .iter()
            .filter_map(|token| token.strip_prefix("new-test="))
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
            .filter(|token| !token.starts_with("changed-path=") && !token.starts_with("new-test="));
        let prose_chars = prose
            .flat_map(|token| token.chars())
            .filter(|character| character.is_alphanumeric())
            .count();
        if prose_chars < 12 {
            issues.push(format!("item {item} needs substantive item-specific evidence besides its path and test fields"));
            continue;
        }
        if !safe_rust_path(paths[0]) || !rust_identifier(tests[0]) {
            issues.push(format!(
                "item {item} has an invalid changed path or Rust test name"
            ));
            continue;
        }
        citations.push(Citation {
            item: usize::from(item),
            marker: marker.to_owned(),
            test: tests[0].to_owned(),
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
                    output::output_proves_test(captured_output, *nextest, &citation.test)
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

pub(in crate::core::implementation::verification::prepare) fn attach_verified_commands(
    report: &mut Report,
    bindings: Option<&[VerifiedTestCommand]>,
) -> anyhow::Result<()> {
    let Some(bindings) = bindings else {
        return Ok(());
    };
    for binding in bindings {
        let rows = report
            .acceptance_criteria
            .iter_mut()
            .filter(|criterion| {
                criterion.evidence.split_ascii_whitespace().next() == Some(&binding.marker)
                    && criterion
                        .evidence
                        .contains(&format!("changed-path={}", binding.changed_path))
                    && criterion
                        .evidence
                        .contains(&format!("new-test={}", binding.test))
            })
            .collect::<Vec<_>>();
        anyhow::ensure!(
            rows.len() == 1,
            "verified new-test command could not be attached to its unique checklist report row"
        );
        let evidence = &mut rows.into_iter().next().expect("one report row").evidence;
        anyhow::ensure!(
            !evidence.contains("new-test-command-sha256="),
            "provider supplied an application-reserved new-test command binding"
        );
        evidence.push_str(&format!(
            " new-test-command-sha256={}",
            binding.command_sha256
        ));
    }
    Ok(())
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

fn rust_identifier(name: &str) -> bool {
    let mut characters = name.chars();
    characters
        .next()
        .is_some_and(|first| first == '_' || first.is_ascii_alphabetic())
        && characters.all(|character| character == '_' || character.is_ascii_alphanumeric())
}

#[cfg(test)]
#[path = "new_rust_test_gate_tests.rs"]
mod tests;
