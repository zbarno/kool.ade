use super::*;
mod references;

const MAX_DIAGNOSTIC_BYTES: usize = 1_500;
const MAX_REFERENCES: usize = 5;

pub(in crate::core::implementation::verification::prepare::attempts::verify) fn blocked_report_diagnostic(
    report: &Report,
    repair: Option<&crate::core::implementation::ManagerRepairContextV1>,
    lifecycle_task_uid: Option<&str>,
    direction: Option<&crate::core::planning_work::TaskDecisionRecordV1>,
    latest_decision_uid: Option<&str>,
    repo: &Path,
    runner: &Runner,
) -> Option<String> {
    if report.status != crate::core::implementation::ReportStatus::Blocked
        || report.blocker_disposition
            != crate::core::implementation::BlockerDisposition::MachineRepair
    {
        return None;
    }
    let repair = repair?;
    let lifecycle_task_uid = lifecycle_task_uid?;
    if repair.is_runtime_qa() || repair.validate().is_err() {
        return None;
    }
    let direction = direction?;
    if direction.task_uid != lifecycle_task_uid
        || !crate::core::implementation::repair_checklist::requires_new_rust_tests(Some(direction))
    {
        return None;
    }
    let checklist =
        crate::core::implementation::repair_checklist::parse(Some(direction), latest_decision_uid)
            .ok()??;
    let items = checklist.items;
    let reviewed_head = &repair.reviewed_head_sha;

    let changed = match changed_rust_paths(repo, runner, reviewed_head) {
        Ok(changed) => changed,
        Err(_) => {
            let mut output =
                String::from("Source audit inconclusive; reviewed-head comparison unavailable.\n");
            for number in items {
                let mut lines = vec![format!(
                    "Item {number}: source and test status inconclusive."
                )];
                if let Some(path) = checklist.required_sources.get(&number) {
                    lines.push(format!(
                        "Item {number}: required source {path} status inconclusive against the reviewed head."
                    ));
                }
                if let Some(test) = checklist.required_tests.get(&number) {
                    lines.push(format!(
                        "Item {number}: required new test {test} status inconclusive against the reviewed head."
                    ));
                }
                for line in lines {
                    if output.len() + line.len() + 1 + 120 > MAX_DIAGNOSTIC_BYTES {
                        break;
                    }
                    output.push_str(&line);
                    output.push('\n');
                }
            }
            output.push_str("Source matches and compile-only checks are not passing tests.");
            return Some(output);
        }
    };
    let mut lines = Vec::new();
    let mut reference_lines = Vec::new();
    let mut references_checked = 0usize;
    let mut references_omitted = false;
    for (number, paths) in references::direction_source_references(&direction.text, &items) {
        for path in paths {
            if references_checked == MAX_REFERENCES {
                references_omitted = true;
                break;
            }
            references_checked += 1;
            if changed.contains(&path) {
                continue;
            }
            if !reviewed_path_exists(repo, runner, reviewed_head, &path) {
                reference_lines.push(format!(
                    "Item {number}: referenced source status inconclusive."
                ));
                continue;
            }
            reference_lines.push(format!("Item {number}: {path} unchanged (context only)."));
        }
        if references_omitted {
            break;
        }
    }
    if references_omitted {
        reference_lines.push("More safe source references omitted.".into());
    }

    let mut used_tests = BTreeSet::new();
    for number in &items {
        if let Some(path) = checklist.required_sources.get(number) {
            let changed =
                super::required_source::changed_from_reviewed(repo, runner, reviewed_head, path);
            lines.push(if changed {
                format!("Item {number}: required source {path} changed from the reviewed head.")
            } else {
                format!("Item {number}: required source {path} is unchanged or inconclusive against the reviewed head.")
            });
        }
        if let Some(required) = checklist.required_tests.get(number) {
            let required_binding =
                cited_binding(report, latest_decision_uid.unwrap_or_default(), *number);
            let satisfied = required_binding.as_ref().is_some_and(|(path, test)| {
                changed.contains(path)
                    && crate::core::implementation::repair_checklist::required_test_name_matches(
                        required, test,
                    )
                    && matches!(
                        contains_new_test(repo, runner, reviewed_head, path, test),
                        Ok(test_source::TestFunctionEvidence::Substantive)
                    )
            });
            lines.push(if satisfied {
                format!("Item {number}: required new test {required} is present in its cited changed source.")
            } else {
                format!("Item {number}: required new test {required} is absent or unsupported by its cited changed source.")
            });
        }
        match cited_binding(report, latest_decision_uid.unwrap_or_default(), *number) {
            Some((path, test)) if changed.contains(&path) && used_tests.insert(test.clone()) => {
                match contains_new_test(repo, runner, reviewed_head, &path, &test) {
                    Ok(test_source::TestFunctionEvidence::Substantive) => lines.push(format!(
                        "Item {number}: exact cited binding is supported by changed source."
                    )),
                    Ok(test_source::TestFunctionEvidence::DirectTestForwarder) => lines.push(format!(
                        "Item {number}: cited test only forwards to another test in the same module; add assertions for the changed behavior."
                    )),
                    Ok(test_source::TestFunctionEvidence::Missing) => lines.push(format!(
                        "Item {number}: cited changed-path/new-test binding is not supported by changed source."
                    )),
                    Err(_) => lines.push(format!(
                        "Item {number}: cited changed-path/new-test binding is inconclusive against the reviewed head."
                    )),
                }
            }
            Some((path, _))
                if !changed.contains(&path)
                    && safe_report_path_for_display(&path)
                    && reviewed_path_exists(repo, runner, reviewed_head, &path) =>
            {
                lines.push(format!(
                    "Item {number}: cited path {path} unchanged; new-test binding rejected."
                ));
            }
            Some((path, _)) if !changed.contains(&path) => lines.push(format!(
                "Item {number}: cited path unchanged; new-test binding rejected."
            )),
            Some((_, _)) | None => lines.push(format!(
                "Item {number}: exact cited changed-path/new-test binding is absent or invalid."
            )),
        }
    }
    lines.extend(reference_lines);
    if lines.is_empty() {
        return None;
    }
    let footer = "Source matches and compile-only checks are not passing tests.";
    let mut output =
        String::from("Bounded source audit (references are context, not edit mandates):\n");
    for line in lines {
        if output.len() + line.len() + 1 + footer.len() > MAX_DIAGNOSTIC_BYTES {
            break;
        }
        output.push_str(&line);
        output.push('\n');
    }
    output.push_str(footer);
    Some(output)
}

fn safe_report_path_for_display(path: &str) -> bool {
    safe_rust_path(path)
        && path.len() <= 96
        && path
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'/' | b'.'))
}

fn reviewed_path_exists(repo: &Path, runner: &Runner, head: &str, path: &str) -> bool {
    if !safe_rust_path(path) {
        return false;
    }
    let object = format!("{head}:{path}");
    runner
        .git_output_bounded(repo, &["cat-file", "-e", &object], 64)
        .is_ok()
}

fn cited_binding(report: &Report, decision_uid: &str, number: u8) -> Option<(String, String)> {
    let marker = format!("direction_item={decision_uid}/{number}");
    let rows = report
        .acceptance_criteria
        .iter()
        .filter(|criterion| {
            criterion
                .evidence
                .split_whitespace()
                .any(|token| token == marker.as_str())
        })
        .collect::<Vec<_>>();
    if rows.len() != 1 || rows[0].evidence.split_whitespace().next() != Some(marker.as_str()) {
        return None;
    }
    let evidence = &rows[0].evidence;
    let tokens = evidence.split_whitespace().collect::<Vec<_>>();
    if tokens
        .iter()
        .skip(1)
        .any(|token| token.starts_with("direction_item=") || token.starts_with("work_id="))
    {
        return None;
    }
    let paths = tokens
        .iter()
        .filter_map(|token| token.strip_prefix("changed-path="))
        .collect::<Vec<_>>();
    let tests = tokens
        .iter()
        .filter_map(|token| token.strip_prefix("new-test="))
        .collect::<Vec<_>>();
    if paths.len() != 1
        || tests.len() != 1
        || !safe_rust_path(paths[0])
        || paths[0].len() > 192
        || !paths[0].chars().all(|character| !character.is_control())
        || tests[0].len() > 128
        || crate::core::implementation::repair_checklist::test_leaf(tests[0]).is_none()
    {
        return None;
    }
    let prose_chars = tokens
        .iter()
        .skip(1)
        .filter(|token| !token.starts_with("changed-path=") && !token.starts_with("new-test="))
        .flat_map(|token| token.chars())
        .filter(|character| character.is_alphanumeric())
        .count();
    if prose_chars < 12 {
        return None;
    }
    let test = crate::core::implementation::repair_checklist::test_leaf(tests[0])?;
    Some((paths[0].to_owned(), test.to_owned()))
}

#[cfg(test)]
#[path = "blocked_diagnostic_tests.rs"]
mod tests;
