use super::*;
mod binding;
mod references;
use binding::{cited_binding, reviewed_path_exists, safe_report_path_for_display};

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

    let changed = match super::competing_tests::changed_rust_paths(repo, runner, reviewed_head) {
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
                    && super::competing_tests::exists(repo, &changed, path, test).ok()
                        == Some(false)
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
        if let Some(required) = checklist.required_test_calls.get(number) {
            let contract = cited_binding(report, latest_decision_uid.unwrap_or_default(), *number)
                .filter(|(path, _)| changed.contains(path))
                .and_then(|(path, test)| {
                    if super::competing_tests::exists(repo, &changed, &path, &test).ok()? {
                        return None;
                    }
                    super::contains_new_test(repo, runner, reviewed_head, &path, &test)
                        .ok()
                        .filter(|evidence| {
                            *evidence == super::test_source::TestFunctionEvidence::Substantive
                        })
                        .and_then(|_| {
                            super::required_test_calls::evidence(repo, &path, &test, required)
                        })
                });
            match contract {
                Some(evidence) if evidence.missing_calls.is_empty() && evidence.has_assertion => {
                    lines.push(format!(
                        "Item {number}: required direct calls and assertion macro are present."
                    ));
                }
                Some(evidence) => {
                    lines.push(format!(
                        "Item {number}: required test evidence is {}.",
                        super::required_test_calls::details(&evidence)
                    ));
                }
                None => lines.push(format!(
                    "Item {number}: required test calls and assertion are unverified because the exact cited new test is unavailable."
                )),
            }
        }
        match cited_binding(report, latest_decision_uid.unwrap_or_default(), *number) {
            Some((path, test)) if changed.contains(&path) && used_tests.insert(test.clone()) => {
                match contains_new_test(repo, runner, reviewed_head, &path, &test) {
                    Ok(test_source::TestFunctionEvidence::Substantive) => {
                        match super::competing_tests::exists(
                            repo, &changed, &path, &test,
                        ) {
                            Ok(true) => lines.push(format!(
                                "Item {number}: cited test `{test}` also has a new declaration in another changed Rust file; binding rejected."
                            )),
                            Ok(false) => lines.push(format!(
                                "Item {number}: exact cited binding is supported by changed source."
                            )),
                            Err(_) => lines.push(format!(
                                "Item {number}: competing new-test declarations are inconclusive against changed source."
                            )),
                        }
                    }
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

#[cfg(test)]
#[path = "blocked_diagnostic_tests.rs"]
mod tests;
