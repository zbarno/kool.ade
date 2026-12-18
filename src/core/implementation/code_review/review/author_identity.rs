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

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct QaCorrectionHandoffV1 {
    schema_version: u8,
    lifecycle_task_uid: String,
    planning_item_uid: String,
    approved_plan_sha256: String,
    operator_decision_uid: String,
    reviewed_head_sha: String,
    reviewed_diff_sha256: String,
    verified_report_sha256: String,
    execution_id: String,
    session_id: String,
}

const QA_CORRECTION_HANDOFF_FILE: &str = "qa-correction-verified-handoff-v1.json";
const MAX_QA_CORRECTION_HANDOFF_BYTES: u64 = 4096;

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

pub(in crate::core::implementation) fn persist_verified_author_identity(
    dir: &Path,
    head: &str,
    report: &[u8],
    author: &ReviewExecutionIdentity,
) -> anyhow::Result<()> {
    ensure_identity(author, "verified implementation author")?;
    anyhow::ensure!(
        !report.is_empty() && report.len() <= 4 * 1024 * 1024,
        "Verified report is missing or exceeds the saved author binding limit"
    );
    crate::artifacts::atomic_write_bytes(
        &dir.join("verified-author-identity-v1.json"),
        &serde_json::to_vec(&VerifiedAuthorIdentityV1 {
            schema_version: 1,
            verified_head: head.to_owned(),
            verified_report_sha256: digest(report),
            execution_id: author.execution_id.clone(),
            session_id: author.session_id.clone(),
        })?,
    )?;
    Ok(())
}

pub(in crate::core::implementation) fn load_saved_verified_author_identity(
    dir: &Path,
    head: &str,
) -> anyhow::Result<ReviewExecutionIdentity> {
    let path = dir.join("verified-author-identity-v1.json");
    let metadata = fs::symlink_metadata(&path)?;
    anyhow::ensure!(
        metadata.is_file() && !metadata.file_type().is_symlink() && metadata.len() <= 2048,
        "Independent code review is blocked: saved author identity is missing or invalid"
    );
    let identity: VerifiedAuthorIdentityV1 = serde_json::from_slice(&fs::read(path)?)?;
    anyhow::ensure!(
        identity.schema_version == 1
            && identity.verified_head == head
            && identity.verified_report_sha256 == verified_report_sha256(dir)?,
        "Independent code review is blocked: saved author identity does not match the verified head and report"
    );
    let author = ReviewExecutionIdentity {
        execution_id: identity.execution_id,
        session_id: identity.session_id,
        runtime_qa_screenshot_review: None,
    };
    ensure_identity(&author, "saved verified author")?;
    Ok(author)
}

pub(in crate::core::implementation) fn persist_qa_correction_handoff(
    dir: &Path,
    task: &crate::core::lifecycle::TaskRecord,
    planning_item_uid: &str,
    report: &[u8],
    author: &ReviewExecutionIdentity,
) -> anyhow::Result<()> {
    let authorization = task
        .qa_correction_authorization
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("QA correction authorization is missing"))?;
    anyhow::ensure!(
        task.phase == crate::core::lifecycle::TaskPhase::Running
            && task.planning_item_uid.as_deref() == Some(planning_item_uid)
            && task.task_uid == authorization.task_uid,
        "QA correction handoff no longer matches its running lifecycle task"
    );
    ensure_identity(author, "verified implementation author")?;
    anyhow::ensure!(
        !report.is_empty() && report.len() <= 4 * 1024 * 1024,
        "Verified report is missing or exceeds the saved author binding limit"
    );
    let handoff = QaCorrectionHandoffV1 {
        schema_version: 1,
        lifecycle_task_uid: task.task_uid.clone(),
        planning_item_uid: planning_item_uid.to_owned(),
        approved_plan_sha256: authorization.approved_plan_sha256.clone(),
        operator_decision_uid: authorization.operator_decision_uid.clone(),
        reviewed_head_sha: authorization.reviewed_head_sha.clone(),
        reviewed_diff_sha256: authorization.reviewed_diff_sha256.clone(),
        verified_report_sha256: digest(report),
        execution_id: author.execution_id.clone(),
        session_id: author.session_id.clone(),
    };
    let bytes = serde_json::to_vec(&handoff)?;
    anyhow::ensure!(
        bytes.len() <= MAX_QA_CORRECTION_HANDOFF_BYTES as usize,
        "QA correction handoff exceeds its private storage limit"
    );
    crate::artifacts::atomic_write_bytes(&dir.join(QA_CORRECTION_HANDOFF_FILE), &bytes)?;
    Ok(())
}

pub(in crate::core::implementation) fn restore_qa_correction_author_identity(
    dir: &Path,
    task: &crate::core::lifecycle::TaskRecord,
    planning_item_uid: &str,
    verified_head: &str,
    report: &[u8],
) -> anyhow::Result<()> {
    let authorization = task
        .qa_correction_authorization
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("QA correction authorization is missing"))?;
    let path = dir.join(QA_CORRECTION_HANDOFF_FILE);
    let metadata = fs::symlink_metadata(&path)?;
    anyhow::ensure!(
        metadata.is_file()
            && !metadata.file_type().is_symlink()
            && metadata.len() <= MAX_QA_CORRECTION_HANDOFF_BYTES,
        "Interrupted QA correction handoff is missing or invalid"
    );
    let handoff: QaCorrectionHandoffV1 = serde_json::from_slice(&fs::read(path)?)?;
    anyhow::ensure!(
        handoff.schema_version == 1
            && handoff.lifecycle_task_uid == task.task_uid
            && handoff.planning_item_uid == planning_item_uid
            && handoff.approved_plan_sha256 == authorization.approved_plan_sha256
            && handoff.operator_decision_uid == authorization.operator_decision_uid
            && handoff.reviewed_head_sha == authorization.reviewed_head_sha
            && handoff.reviewed_diff_sha256 == authorization.reviewed_diff_sha256
            && handoff.verified_report_sha256 == digest(report)
            && verified_head != authorization.reviewed_head_sha,
        "Interrupted QA correction handoff does not match its authorization, report, or changed candidate"
    );
    let author = ReviewExecutionIdentity {
        execution_id: handoff.execution_id,
        session_id: handoff.session_id,
        runtime_qa_screenshot_review: None,
    };
    ensure_identity(&author, "saved verified author")?;
    persist_verified_author_identity(dir, verified_head, report, &author)
}

pub(in crate::core::implementation) fn clear_qa_correction_handoff(
    dir: &Path,
) -> anyhow::Result<()> {
    let path = dir.join(QA_CORRECTION_HANDOFF_FILE);
    match fs::symlink_metadata(&path) {
        Ok(metadata) if metadata.is_file() && !metadata.file_type().is_symlink() => {
            fs::remove_file(path)?;
            Ok(())
        }
        Ok(_) => anyhow::bail!("QA correction handoff file is invalid"),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

pub(in crate::core::implementation::code_review) fn load_bound_verified_report(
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
