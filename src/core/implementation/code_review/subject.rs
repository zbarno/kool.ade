use serde::Serialize;
use std::{fs, path::Path};

pub(super) struct FrozenDiff {
    pub(super) text: String,
    pub(super) hash: String,
    pub(super) paths: Vec<String>,
}

pub(super) fn load_frozen_diff(
    dir: &Path,
    state: &super::Implementation,
    head: &str,
    runner: &super::Runner,
) -> anyhow::Result<FrozenDiff> {
    let diff_path = dir.join("code-review-subject.patch");
    runner.git_to_file_bounded(
        &state.task_repository,
        &[
            "diff",
            "--binary",
            &format!("{}...{}", state.base_commit, head),
        ],
        &diff_path,
        super::super::MAX_REVIEW_DIFF_BYTES,
    )?;
    let bytes = fs::read(&diff_path)?;
    let text = String::from_utf8(bytes.clone()).map_err(|_| {
        anyhow::anyhow!(
            "Independent code review is blocked: complete diff is not UTF-8 review evidence"
        )
    })?;
    let paths = runner
        .git(
            &state.task_repository,
            &[
                "diff",
                "--name-only",
                "-z",
                &format!("{}...{}", state.base_commit, head),
            ],
        )?
        .split('\0')
        .filter(|path| !path.is_empty())
        .map(str::to_owned)
        .collect();
    Ok(FrozenDiff {
        hash: super::digest(&bytes),
        text,
        paths,
    })
}

#[derive(Clone, Serialize)]
pub(in crate::core::implementation::code_review) struct ReviewSubject<'a> {
    pub(in crate::core::implementation::code_review) task_uid: &'a str,
    pub(in crate::core::implementation::code_review) feature_uid: &'a str,
    pub(in crate::core::implementation::code_review) approved_plan_hash: &'a str,
    pub(in crate::core::implementation::code_review) task_spec_revision: &'a str,
    pub(in crate::core::implementation::code_review) task_clone_head_sha: &'a str,
    pub(in crate::core::implementation::code_review) base_sha: &'a str,
    pub(in crate::core::implementation::code_review) full_diff_hash: &'a str,
    pub(in crate::core::implementation::code_review) linked_subtask_ids: &'a [String],
    pub(in crate::core::implementation::code_review) affected_paths: &'a [String],
    pub(in crate::core::implementation::code_review) requirement_matrix: &'a [String],
    pub(in crate::core::implementation::code_review) test_execution_receipts: &'a [String],
    pub(in crate::core::implementation::code_review) build_artifacts: &'a [String],
    pub(in crate::core::implementation::code_review) runtime_qa_receipt_ids: &'a [String],
    pub(in crate::core::implementation::code_review) existing_review_attempt_ids: &'a [String],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(in crate::core::implementation::code_review) repair_checklist_sha256: Option<&'a str>,
}
