use super::*;

pub(super) fn safe_report_path_for_display(path: &str) -> bool {
    super::super::competing_tests::safe_rust_path(path)
        && path.len() <= 96
        && path
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'/' | b'.'))
}

pub(super) fn reviewed_path_exists(repo: &Path, runner: &Runner, head: &str, path: &str) -> bool {
    if !super::super::competing_tests::safe_rust_path(path) {
        return false;
    }
    let object = format!("{head}:{path}");
    runner
        .git_output_bounded(repo, &["cat-file", "-e", &object], 64)
        .is_ok()
}

pub(super) fn cited_binding(
    report: &Report,
    decision_uid: &str,
    number: u8,
) -> Option<(String, String)> {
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
    let fields = crate::core::implementation::repair_checklist::report_citation_fields(&tokens)?;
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
    if paths.len() != 1
        || tests.len() != 1
        || !super::super::competing_tests::safe_rust_path(paths[0])
        || paths[0].len() > 192
        || !paths[0].chars().all(|character| !character.is_control())
        || tests[0].len() > 128
        || crate::core::implementation::repair_checklist::reported_test_name(tests[0]).is_none()
    {
        return None;
    }
    let prose_chars = tokens
        .iter()
        .skip(1)
        .enumerate()
        .filter(|(offset, _)| !fields.iter().any(|(index, _, _)| index == &(*offset + 1)))
        .map(|(_, token)| token)
        .flat_map(|token| token.chars())
        .filter(|character| character.is_alphanumeric())
        .count();
    if prose_chars < 12 {
        return None;
    }
    let test = crate::core::implementation::repair_checklist::test_leaf(
        crate::core::implementation::repair_checklist::reported_test_name(tests[0])?,
    )?;
    Some((paths[0].to_owned(), test.to_owned()))
}
