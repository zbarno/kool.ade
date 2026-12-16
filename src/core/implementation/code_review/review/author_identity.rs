use super::*;

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct VerifiedAuthorIdentityV1 {
    schema_version: u8,
    verified_head: String,
    verified_report_sha256: String,
    execution_id: String,
    session_id: String,
}

fn verified_report_sha256(dir: &Path) -> anyhow::Result<String> {
    let path = dir.join("verified-report.json");
    let metadata = fs::symlink_metadata(&path)?;
    anyhow::ensure!(
        metadata.is_file()
            && !metadata.file_type().is_symlink()
            && metadata.len() <= 4 * 1024 * 1024,
        "Independent code review is blocked: verified report is missing or invalid"
    );
    let report = fs::read(path)?;
    anyhow::ensure!(
        !report.is_empty(),
        "Independent code review is blocked: verified report is empty"
    );
    Ok(digest(&report))
}

pub(super) fn load_bound_verified_report(
    dir: &Path,
    head: &str,
    expected_author: Option<&ReviewExecutionIdentity>,
) -> anyhow::Result<String> {
    let path = dir.join("verified-author-identity-v1.json");
    let metadata = fs::symlink_metadata(&path)?;
    anyhow::ensure!(
        metadata.is_file() && !metadata.file_type().is_symlink() && metadata.len() <= 2048,
        "Independent code review is blocked: saved author identity is missing or invalid"
    );
    let identity: VerifiedAuthorIdentityV1 = serde_json::from_slice(&fs::read(path)?)?;
    let report_path = dir.join("verified-report.json");
    let report_metadata = fs::symlink_metadata(&report_path)?;
    anyhow::ensure!(
        report_metadata.is_file()
            && !report_metadata.file_type().is_symlink()
            && report_metadata.len() <= 4 * 1024 * 1024,
        "Independent code review is blocked: verified report is missing or invalid"
    );
    let bytes = fs::read(report_path)?;
    anyhow::ensure!(
        identity.schema_version == 1
            && identity.verified_head == head
            && identity.verified_report_sha256 == digest(&bytes),
        "Independent code review is blocked: verified report is not bound to the saved verified author and head"
    );
    if let Some(expected_author) = expected_author {
        anyhow::ensure!(
            identity.execution_id == expected_author.execution_id
                && identity.session_id == expected_author.session_id,
            "Independent code review is blocked: author identity does not match the bound verified report"
        );
    }
    ensure_identity(
        &ReviewExecutionIdentity {
            execution_id: identity.execution_id,
            session_id: identity.session_id,
            runtime_qa_screenshot_review: None,
        },
        "saved verified author",
    )?;
    String::from_utf8(bytes).map_err(Into::into)
}

pub(in crate::core::implementation) fn validate_review_retry_inputs(
    dir: &Path,
    state: &Implementation,
    runner: &Runner,
) -> anyhow::Result<()> {
    let head = state.verified_head.as_deref().ok_or_else(|| {
        anyhow::anyhow!("CodeReviewer recovery is blocked: saved verified head is missing")
    })?;
    anyhow::ensure!(
        git_head(runner, &state.task_repository)? == head,
        "CodeReviewer recovery is blocked: task clone tip changed from the saved verified head"
    );
    anyhow::ensure!(
        runner
            .git(&state.task_repository, &["status", "--porcelain"])?
            .trim()
            .is_empty(),
        "CodeReviewer recovery is blocked: task clone has uncommitted changes"
    );
    let expected_report = verified_report_sha256(dir)?;
    let path = dir.join("verified-author-identity-v1.json");
    let metadata = fs::symlink_metadata(&path)?;
    anyhow::ensure!(
        metadata.is_file() && !metadata.file_type().is_symlink() && metadata.len() <= 2048,
        "CodeReviewer recovery is blocked: saved author identity is missing or invalid"
    );
    let saved: VerifiedAuthorIdentityV1 = serde_json::from_slice(&fs::read(path)?)?;
    anyhow::ensure!(
        saved.schema_version == 1
            && saved.verified_head == head
            && saved.verified_report_sha256 == expected_report,
        "CodeReviewer recovery is blocked: saved author identity does not match the verified head and report"
    );
    Ok(())
}

pub(in crate::core::implementation::code_review) fn resolve_review_author(
    dir: &Path,
    head: &str,
    harness: &dyn AiHarness,
    arbitration_author: Option<&ReviewExecutionIdentity>,
) -> anyhow::Result<ReviewExecutionIdentity> {
    let refresh_resume =
        crate::core::implementation::load_code_review_refresh_for_state(dir, Some(head))?.is_some();
    let path = dir.join("verified-author-identity-v1.json");
    if refresh_resume {
        let metadata = fs::symlink_metadata(&path)?;
        anyhow::ensure!(
            metadata.is_file() && !metadata.file_type().is_symlink() && metadata.len() <= 2048,
            "Independent code review is blocked: saved author identity is missing or invalid"
        );
        let saved: VerifiedAuthorIdentityV1 = serde_json::from_slice(&fs::read(&path)?)?;
        anyhow::ensure!(
            saved.schema_version == 1
                && saved.verified_head == head
                && saved.verified_report_sha256 == verified_report_sha256(dir)?,
            "Independent code review is blocked: saved author identity does not match the verified head and report"
        );
        let author = ReviewExecutionIdentity {
            execution_id: saved.execution_id,
            session_id: saved.session_id,
            runtime_qa_screenshot_review: None,
        };
        ensure_identity(&author, "saved verified author")?;
        if let Some(expected) = arbitration_author {
            anyhow::ensure!(
                author.execution_id == expected.execution_id
                    && author.session_id == expected.session_id,
                "Independent code review is blocked: arbitration author differs from the saved verified author"
            );
        }
        return Ok(author);
    }
    if let Some(author) = arbitration_author {
        ensure_identity(author, "arbitration author")?;
        return Ok(author.clone());
    }

    let author = harness.current_execution_identity().ok_or_else(|| {
        anyhow::anyhow!(
            "Independent code review is blocked: controller author run/session receipt is unavailable"
        )
    })?;
    ensure_identity(&author, "author")?;
    let report_sha256 = verified_report_sha256(dir)?;
    crate::artifacts::atomic_write_bytes(
        &path,
        &serde_json::to_vec(&VerifiedAuthorIdentityV1 {
            schema_version: 1,
            verified_head: head.to_owned(),
            verified_report_sha256: report_sha256,
            execution_id: author.execution_id.clone(),
            session_id: author.session_id.clone(),
        })?,
    )?;
    Ok(author)
}

#[cfg(test)]
#[path = "author_identity_tests.rs"]
mod tests;
