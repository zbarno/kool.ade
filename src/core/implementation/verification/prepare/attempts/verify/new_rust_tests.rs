use super::*;
use std::collections::BTreeSet;
mod reviewed_commit;
mod test_source;
#[cfg(test)]
mod tests;

const MAX_DIFF_BYTES: u64 = 512 * 1024;
const MAX_SOURCE_BYTES: u64 = 1024 * 1024;

pub(in crate::core::implementation::verification::prepare) fn validate_opt_in_checklist(
    report: &Report,
    repair: &crate::core::implementation::ManagerRepairContextV1,
    direction: Option<&crate::core::planning_work::TaskDecisionRecordV1>,
    latest_decision_uid: Option<&str>,
    repo: &Path,
    runner: &Runner,
) -> anyhow::Result<Option<evidence::ChecklistMarkerRejection>> {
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
    let Some(reviewed_head) =
        (!repair.reviewed_head_sha.is_empty()).then_some(repair.reviewed_head_sha.as_str())
    else {
        return Ok(None);
    };
    let decision_uid = latest_decision_uid.unwrap_or_default();
    let changed = changed_rust_paths(repo, runner, reviewed_head)?;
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
        let paths = row
            .iter()
            .filter_map(|token| token.strip_prefix("changed-path="))
            .collect::<Vec<_>>();
        let tests = row
            .iter()
            .filter_map(|token| token.strip_prefix("new-test="))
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
        let test = tests[0];
        if !safe_rust_path(path) {
            rejected.push((number, "has an unsafe or non-Rust changed-path".into()));
            continue;
        }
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
        match contains_new_test(repo, runner, reviewed_head, path, test)? {
            true => {}
            false => rejected.push((
                number,
                format!(
                    "does not add test `{test}` in its cited file compared with the reviewed head"
                ),
            )),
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
        "Checklist new-test evidence rejected for item IDs [{}]: {detail}. Add a distinct #[test] or #[tokio::test] function in each cited changed Rust file, ensure both the test attribute and function are newly added after the exact reviewed_head_sha, and report exactly one changed-path=src/file.rs and new-test=rust_test_name per direction_item row. Correct the evidence and missing regression tests before verification; do not rerun suites solely to fix evidence formatting.",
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

fn safe_rust_path(path: &str) -> bool {
    if !path.starts_with("src/") || !path.ends_with(".rs") || path.contains('\\') {
        return false;
    }
    if path
        .split('/')
        .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return false;
    }
    Path::new(path)
        .components()
        .all(|component| matches!(component, std::path::Component::Normal(_)))
}

fn rust_identifier(name: &str) -> bool {
    let Some(first) = name.chars().next() else {
        return false;
    };
    (first == '_' || first.is_ascii_alphabetic())
        && name
            .chars()
            .all(|character| character == '_' || character.is_ascii_alphanumeric())
}

fn changed_rust_paths(
    repo: &Path,
    runner: &Runner,
    head: &str,
) -> anyhow::Result<BTreeSet<String>> {
    let tracked = runner.git_output_bounded(
        repo,
        &["diff", "--name-only", "-z", head, "--"],
        MAX_DIFF_BYTES,
    )?;
    let untracked = runner.git_output_bounded(
        repo,
        &["ls-files", "--others", "--exclude-standard", "-z"],
        MAX_DIFF_BYTES,
    )?;
    Ok(tracked
        .split('\0')
        .chain(untracked.split('\0'))
        .filter(|path| !path.is_empty() && safe_rust_path(path))
        .map(str::to_owned)
        .collect())
}

fn contains_new_test(
    repo: &Path,
    runner: &Runner,
    head: &str,
    path: &str,
    name: &str,
) -> anyhow::Result<bool> {
    if ensure_regular_no_symlink(repo, path).is_err() {
        return Ok(false);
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
        return Ok(false);
    }
    let Ok(source) = std::str::from_utf8(&source) else {
        return Ok(false);
    };
    if !test_source::has_test_function(source, name) {
        return Ok(false);
    }
    Ok(!reviewed_commit::contains_test(repo, runner, head, name)?)
}

fn ensure_regular_no_symlink(repo: &Path, relative: &str) -> anyhow::Result<()> {
    let mut current = repo.to_path_buf();
    for component in Path::new(relative).components() {
        let std::path::Component::Normal(component) = component else {
            anyhow::bail!("Rust source path contains an unsafe component");
        };
        current.push(component);
        let metadata = std::fs::symlink_metadata(&current)?;
        anyhow::ensure!(
            !metadata.file_type().is_symlink(),
            "Rust source path traverses a symlink"
        );
    }
    let metadata = std::fs::symlink_metadata(current)?;
    anyhow::ensure!(
        metadata.is_file(),
        "Cited Rust source is not a regular file"
    );
    Ok(())
}
