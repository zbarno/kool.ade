use super::*;
use crate::core::implementation::repair_checklist::rust_identifier;
use std::collections::BTreeSet;
mod blocked_diagnostic;
mod competing_tests;
mod required_source;
mod required_test_calls;
mod reviewed_commit;
mod source_tokens;
mod test_source;
pub(super) use blocked_diagnostic::blocked_report_diagnostic;
use competing_tests::safe_rust_path;
#[cfg(test)]
mod tests;

const MAX_DIFF_BYTES: u64 = 512 * 1024;
const MAX_SOURCE_BYTES: u64 = 1024 * 1024;

pub(in crate::core::implementation) fn is_direct_test_forwarder(source: &str, name: &str) -> bool {
    test_source::test_function_evidence(source, name)
        == test_source::TestFunctionEvidence::DirectTestForwarder
}

pub(in crate::core::implementation::verification::prepare) fn validate_opt_in_checklist(
    report: &Report,
    repair: &crate::core::implementation::ManagerRepairContextV1,
    direction: Option<&crate::core::planning_work::TaskDecisionRecordV1>,
    latest_decision_uid: Option<&str>,
    repo: &Path,
    runner: &Runner,
) -> anyhow::Result<Option<evidence::ChecklistMarkerRejection>> {
    if repair.is_runtime_qa() {
        if direction.is_some_and(|direction| {
            crate::core::implementation::repair_checklist::has_item_level_markers(&direction.text)
        }) {
            return Ok(Some(evidence::ChecklistMarkerRejection(
                "Item-level repair checklist markers are unsupported for Runtime QA repairs."
                    .into(),
            )));
        }
        return Ok(None);
    }
    if let Some(direction) = direction {
        crate::core::implementation::repair_checklist::preflight_source_change_markers(
            &direction.text,
        )
        .map_err(|error| {
            evidence::ChecklistMarkerRejection(format!(
                "Checklist source-change evidence rejected: {error:#}. Correct the direction before verification."
            ))
        })?;
    }
    if !crate::core::implementation::repair_checklist::requires_new_rust_tests(direction) {
        return Ok(None);
    }
    let Some(direction) = direction else {
        return Ok(None);
    };
    let checklist = match crate::core::implementation::repair_checklist::parse(
        Some(direction),
        latest_decision_uid,
    ) {
        Ok(Some(checklist)) => checklist,
        Ok(None) => return Ok(None),
        Err(reason) => {
            return Ok(Some(evidence::ChecklistMarkerRejection(format!(
                "Checklist source-change evidence rejected: {reason:#}. Use at most one standalone require-source-change=src/path.rs token inside each opted-in checklist item. Correct the direction before verification."
            ))));
        }
    };
    let items = checklist.items;
    let required_sources = checklist.required_sources;
    let required_tests = checklist.required_tests;
    let Some(reviewed_head) =
        (!repair.reviewed_head_sha.is_empty()).then_some(repair.reviewed_head_sha.as_str())
    else {
        if !required_sources.is_empty() || !checklist.required_test_calls.is_empty() {
            return Ok(Some(evidence::ChecklistMarkerRejection(
                "Checklist source-change and required test-call evidence require the exact reviewed head.".into(),
            )));
        }
        return Ok(None);
    };
    let decision_uid = latest_decision_uid.unwrap_or_default();
    let changed = competing_tests::changed_rust_paths(repo, runner, reviewed_head)?;
    let mut used_tests = BTreeSet::new();
    let mut rejected = Vec::new();

    for number in items {
        let marker = format!("direction_item={decision_uid}/{number}");
        let row = report
            .acceptance_criteria
            .iter()
            .find_map(|criterion| evidence_row(&criterion.evidence, &marker));
        let Some(row) = row else {
            rejected.push((number, "is missing its evidence row".to_owned()));
            continue;
        };
        let Some(fields) =
            crate::core::implementation::repair_checklist::report_citation_fields(&row)
        else {
            rejected.push((
                number,
                "has malformed changed-path or new-test citation fields".into(),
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
            rejected.push((
                number,
                "needs exactly one changed-path=src/file.rs and one new-test=rust_test_name field"
                    .into(),
            ));
            continue;
        }
        let path = paths[0];
        let Some(reported_test) =
            crate::core::implementation::repair_checklist::reported_test_name(tests[0])
        else {
            rejected.push((number, "has an invalid new-test Rust function name".into()));
            continue;
        };
        if required_tests.get(&number).is_some_and(|required| {
            !crate::core::implementation::repair_checklist::required_test_name_matches(
                required,
                reported_test,
            )
        }) {
            rejected.push((
                number,
                format!(
                    "must cite the required new-test name `{}`",
                    required_tests[&number]
                ),
            ));
            continue;
        }
        if !competing_tests::safe_rust_path(path) {
            rejected.push((number, "has an unsafe or non-Rust changed-path".into()));
            continue;
        }
        let Some(test) = crate::core::implementation::repair_checklist::test_leaf(reported_test)
        else {
            rejected.push((number, "has an invalid new-test Rust function name".into()));
            continue;
        };
        if !rust_identifier(test) {
            rejected.push((number, "has an invalid new-test Rust function name".into()));
            continue;
        }
        if !changed.contains(path) {
            rejected.push((
                number,
                "cites a path not changed from the reviewed head".into(),
            ));
            continue;
        }
        if !used_tests.insert(test.to_owned()) {
            rejected.push((
                number,
                "reuses a new-test name already cited by another item".into(),
            ));
            continue;
        }
        if let Some(path) = required_sources.get(&number)
            && !required_source::changed_from_reviewed(repo, runner, reviewed_head, path)
        {
            rejected.push((
                number,
                "does not change the explicitly required existing production source from the reviewed head"
                    .into(),
            ));
            continue;
        }
        let test_evidence = contains_new_test(repo, runner, reviewed_head, path, test)?;
        match test_evidence {
            test_source::TestFunctionEvidence::Substantive => {}
            test_source::TestFunctionEvidence::DirectTestForwarder => rejected.push((
                number,
                format!(
                    "test `{test}` only calls another #[test] function in the same module and does not add an independent regression check; add setup and assertions for the behavior this item changes"
                ),
            )),
            test_source::TestFunctionEvidence::Missing => rejected.push((
                number,
                format!(
                    "does not add test `{test}` in its cited file compared with the reviewed head"
                ),
            )),
        }
        if test_evidence == test_source::TestFunctionEvidence::Substantive
            && competing_tests::exists(repo, &changed, path, test)?
        {
            rejected.push((
                number,
                format!(
                    "has another new `{test}` test declaration in a different changed Rust file"
                ),
            ));
        }
        if let Some(required) = checklist.required_test_calls.get(&number)
            && let Some(reason) = required_test_calls::rejection(repo, path, test, required)
        {
            rejected.push((number, reason));
        }
    }
    if rejected.is_empty() {
        return Ok(None);
    }
    let detail = rejected
        .iter()
        .map(|(number, reason)| format!("{decision_uid}/{number} {reason}"))
        .collect::<Vec<_>>()
        .join("; ");
    Ok(Some(evidence::ChecklistMarkerRejection(format!(
        "Checklist new-test evidence rejected for item IDs [{}]: {detail}. Add a distinct #[test] or #[tokio::test] function in each cited changed Rust file with setup and assertions that exercise the changed behavior; a test that only forwards to another test adds no independent coverage. Ensure both the test attribute and function are newly added after the exact reviewed_head_sha, and report exactly one changed-path=src/file.rs and new-test=rust_test_name per direction_item row. Correct the evidence and missing regression tests before verification; do not rerun suites solely to fix evidence formatting.",
        rejected
            .iter()
            .map(|(number, _)| format!("{decision_uid}/{number}"))
            .collect::<Vec<_>>()
            .join(", ")
    ))))
}

fn evidence_row<'a>(evidence: &'a str, marker: &str) -> Option<Vec<&'a str>> {
    let tokens = evidence.split_whitespace().collect::<Vec<_>>();
    if tokens.first().copied()? != marker
        || tokens
            .iter()
            .filter(|token| token.starts_with("direction_item="))
            .count()
            != 1
    {
        return None;
    }
    let row = tokens[1..]
        .iter()
        .take_while(|token| !token.starts_with("work_id="))
        .copied()
        .collect::<Vec<_>>();
    row.iter().any(|token| !token.contains('=')).then_some(row)
}

fn contains_new_test(
    repo: &Path,
    runner: &Runner,
    head: &str,
    path: &str,
    name: &str,
) -> anyhow::Result<test_source::TestFunctionEvidence> {
    if required_test_calls::ensure_regular_no_symlink(repo, path).is_err() {
        return Ok(test_source::TestFunctionEvidence::Missing);
    }
    let absolute = repo.join(path);
    use std::io::Read as _;
    let mut source = Vec::new();
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
    }
    let read = options
        .open(&absolute)
        .and_then(|file| file.take(MAX_SOURCE_BYTES + 1).read_to_end(&mut source));
    if read.is_err() || source.len() as u64 > MAX_SOURCE_BYTES {
        return Ok(test_source::TestFunctionEvidence::Missing);
    }
    let Ok(source) = std::str::from_utf8(&source) else {
        return Ok(test_source::TestFunctionEvidence::Missing);
    };
    let evidence = test_source::test_function_evidence(source, name);
    if evidence != test_source::TestFunctionEvidence::Substantive {
        return Ok(evidence);
    }
    if reviewed_commit::contains_test(repo, runner, head, name)? {
        Ok(test_source::TestFunctionEvidence::Missing)
    } else {
        Ok(test_source::TestFunctionEvidence::Substantive)
    }
}
