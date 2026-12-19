use super::super::CodeReviewReceiptV1;
use super::Runner;
use super::digest;
use std::path::Path;

const MAX_REVIEWED_SOURCE_BYTES: usize = 512 * 1024;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct FailedChecklistAliasProof {
    pub(crate) item_index: u8,
    pub(crate) item_uid: String,
    pub(crate) changed_path: String,
    pub(crate) test_name: String,
    pub(crate) source_blob_sha256: String,
}

pub(super) struct AliasProofInput<'a> {
    pub(super) repo: &'a Path,
    pub(super) base: &'a str,
    pub(super) head: &'a str,
    pub(super) receipt: &'a CodeReviewReceiptV1,
    pub(super) expected: &'a std::collections::BTreeMap<String, String>,
    pub(super) required_test_by_item: &'a std::collections::BTreeMap<u8, String>,
    pub(super) report: &'a str,
    pub(super) runner: &'a Runner,
}

pub(super) fn for_plan(
    plan: &crate::core::lifecycle::CorrectivePlanV1,
    input: AliasProofInput<'_>,
) -> anyhow::Result<Vec<FailedChecklistAliasProof>> {
    if plan.failed_checklist.is_none() {
        return Ok(Vec::new());
    }
    inspect_failed_aliases(input)
}

pub(super) fn inspect_failed_aliases(
    input: AliasProofInput<'_>,
) -> anyhow::Result<Vec<FailedChecklistAliasProof>> {
    let AliasProofInput {
        repo,
        base,
        head,
        receipt,
        expected,
        required_test_by_item,
        report,
        runner,
    } = input;
    use crate::harness::prompt_catalog::CoverageStatus;

    let checklist = super::super::review::evidence::ValidatedRepairChecklist {
        text: String::new(),
        requirement_ids: expected.keys().cloned().collect(),
        requires_new_rust_tests: true,
    };
    let bindings = super::super::review::checklist_binding::report_bindings(report, &checklist)?;
    let changed = runner.git_output_bounded(
        repo,
        &[
            "diff",
            "--name-only",
            "-z",
            &format!("{base}...{head}"),
            "--",
        ],
        MAX_REVIEWED_SOURCE_BYTES as u64,
    )?;
    let changed_paths = changed
        .split('\0')
        .collect::<std::collections::BTreeSet<_>>();
    let failed = receipt
        .verdict
        .coverage
        .iter()
        .filter(|row| row.status == CoverageStatus::Fail)
        .map(|row| row.requirement.as_str())
        .collect::<std::collections::BTreeSet<_>>();
    let mut proofs = Vec::new();
    let mut cited_leaves = std::collections::BTreeSet::new();
    for binding in bindings
        .iter()
        .filter(|binding| failed.contains(binding.requirement.as_str()))
    {
        anyhow::ensure!(
            expected.contains_key(&binding.requirement)
                && safe_source_path(&binding.changed_path)
                && changed_paths.contains(binding.changed_path.as_str()),
            "failed checklist citation is not an exact path changed since rejection"
        );
        let leaf = insert_cited_leaf(&mut cited_leaves, &binding.new_test)?;
        let marker_index = binding
            .requirement
            .rsplit('/')
            .next()
            .and_then(|value| value.parse::<u8>().ok())
            .and_then(|value| value.checked_sub(1))
            .ok_or_else(|| anyhow::anyhow!("failed checklist marker is malformed"))?;
        if let Some(required) = required_test_by_item.get(&(marker_index + 1)) {
            anyhow::ensure!(
                leaf == required,
                "failed checklist citation does not match the exact previously required test"
            );
        }
        let item_uid = expected[&binding.requirement].clone();
        let object = format!("{head}:{}", binding.changed_path);
        let source = super::git_bytes(repo, &["cat-file", "blob", &object], runner)?;
        anyhow::ensure!(
            source.len() <= MAX_REVIEWED_SOURCE_BYTES,
            "reviewed Rust source exceeds the alias proof bound"
        );
        let source = std::str::from_utf8(&source)?;
        if !crate::core::implementation::verification::is_direct_test_forwarder(source, leaf) {
            continue;
        }
        let previous = source_at(repo, base, &binding.changed_path, runner)?;
        anyhow::ensure!(
            previous.as_deref().is_none_or(|old| {
                !crate::core::implementation::verification::is_direct_test_forwarder(old, leaf)
            }),
            "failed checklist alias was already present at the rejected head"
        );
        proofs.push(FailedChecklistAliasProof {
            item_index: marker_index,
            item_uid,
            changed_path: binding.changed_path.clone(),
            test_name: leaf.to_owned(),
            source_blob_sha256: digest(source.as_bytes()),
        });
    }
    proofs.sort_by_key(|proof| proof.item_index);
    anyhow::ensure!(
        !proofs.is_empty(),
        "no failed checklist item contains a directly rejected test alias"
    );
    Ok(proofs)
}

fn source_at(
    repo: &Path,
    revision: &str,
    path: &str,
    runner: &Runner,
) -> anyhow::Result<Option<String>> {
    let entries = super::git_bytes(repo, &["ls-tree", "-z", revision, "--", path], runner)?;
    if entries.is_empty() {
        return Ok(None);
    }
    let entry = std::str::from_utf8(&entries)?;
    let (metadata, _) = entry
        .split_once('\t')
        .ok_or_else(|| anyhow::anyhow!("rejected source tree entry is malformed"))?;
    let object = metadata
        .split_ascii_whitespace()
        .nth(2)
        .ok_or_else(|| anyhow::anyhow!("rejected source tree object is missing"))?;
    let source = super::git_bytes(repo, &["cat-file", "blob", object], runner)?;
    anyhow::ensure!(
        source.len() <= MAX_REVIEWED_SOURCE_BYTES,
        "rejected Rust source exceeds the alias proof bound"
    );
    Ok(Some(std::str::from_utf8(&source)?.to_owned()))
}

fn insert_cited_leaf<'a>(
    leaves: &mut std::collections::BTreeSet<String>,
    cited: &'a str,
) -> anyhow::Result<&'a str> {
    let leaf = crate::core::implementation::repair_checklist::test_leaf(cited)
        .ok_or_else(|| anyhow::anyhow!("failed checklist test citation is ambiguous"))?;
    anyhow::ensure!(
        leaves.insert(leaf.to_owned()),
        "failed checklist citations have duplicate ambiguous test leaves"
    );
    Ok(leaf)
}

fn safe_source_path(path: &str) -> bool {
    path.starts_with("src/")
        && path.ends_with(".rs")
        && !path
            .chars()
            .any(|character| matches!(character, '\\' | ':' | '\0'))
        && path.split('/').all(|part| {
            !part.is_empty()
                && part != "."
                && part != ".."
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"_.-".contains(&byte))
        })
        && Path::new(path)
            .components()
            .all(|part| matches!(part, std::path::Component::Normal(_)))
}

#[cfg(test)]
#[path = "alias_proof_tests.rs"]
mod tests;
