use super::*;
use sha2::Digest as _;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct QaCorrectionPrecommitHandoffV1 {
    schema_version: u8,
    lifecycle_task_uid: String,
    planning_item_uid: String,
    approved_plan_sha256: String,
    operator_decision_uid: String,
    reviewed_head_sha: String,
    reviewed_diff_sha256: String,
    authorization_sha256: String,
    parent_head_sha: String,
    expected_tree_sha: String,
    verified_report_sha256: String,
    author_execution_id: String,
    author_session_id: String,
}

const QA_CORRECTION_PRECOMMIT_HANDOFF_FILE: &str = "qa-correction-precommit-handoff-v1.json";
const QA_CORRECTION_PENDING_REPORT_FILE: &str = "qa-correction-pending-verified-report.json";

pub(in crate::core::implementation::lifecycle) struct VerifiedHandoffContext<'a> {
    pub(in crate::core::implementation::lifecycle) planning_store: &'a PlanningStore,
    pub(in crate::core::implementation::lifecycle) dir: &'a Path,
    pub(in crate::core::implementation::lifecycle) repository_cache: &'a Path,
    pub(in crate::core::implementation::lifecycle) state: &'a mut Implementation,
    pub(in crate::core::implementation::lifecycle) task: &'a crate::core::lifecycle::TaskRecord,
    pub(in crate::core::implementation::lifecycle) policy_latest_uid: Option<&'a str>,
    pub(in crate::core::implementation::lifecycle) validated_direction:
        Option<&'a crate::core::planning_work::TaskDecisionRecordV1>,
    pub(in crate::core::implementation::lifecycle) runner: &'a Runner,
}

pub(in crate::core::implementation::lifecycle) fn reconcile_verified_handoff(
    input: VerifiedHandoffContext<'_>,
) -> anyhow::Result<bool> {
    let VerifiedHandoffContext {
        planning_store,
        dir,
        repository_cache,
        state,
        task,
        policy_latest_uid,
        validated_direction,
        runner,
    } = input;
    if !task.has_active_qa_correction() {
        return Ok(false);
    }
    let Some(authorization) = task.qa_correction_authorization.as_ref() else {
        return Ok(false);
    };
    if task.phase != crate::core::lifecycle::TaskPhase::Running {
        return Ok(false);
    }
    validate_bindings(
        planning_store,
        repository_cache,
        state,
        task,
        policy_latest_uid,
        validated_direction,
    )?;
    validate_task_checkout(state, runner)?;
    let actual_head = runner.git(&state.task_repository, &["rev-parse", "HEAD"])?;
    if actual_head == authorization.reviewed_head_sha {
        return Ok(false);
    }
    anyhow::ensure!(
        runner
            .git(
                &state.task_repository,
                &["status", "--porcelain", "--untracked-files=all"],
            )?
            .is_empty(),
        "Interrupted QA correction handoff has uncommitted workspace changes"
    );
    let report_path = dir.join(QA_CORRECTION_PENDING_REPORT_FILE);
    let report_metadata = std::fs::symlink_metadata(&report_path)?;
    anyhow::ensure!(
        report_metadata.is_file()
            && !report_metadata.file_type().is_symlink()
            && report_metadata.len() <= 4 * 1024 * 1024,
        "Interrupted QA correction handoff report is missing or invalid"
    );
    let report_bytes = std::fs::read(&report_path)?;
    let report: crate::core::implementation::report::Report =
        serde_json::from_slice(&report_bytes)?;
    crate::core::implementation::report::validate_report(&report, &state.ticket_text)?;
    crate::core::implementation::verification::validate_direction_checklist_evidence(
        &report,
        validated_direction,
        policy_latest_uid,
    )?;
    let handoff_path = dir.join(QA_CORRECTION_PRECOMMIT_HANDOFF_FILE);
    let handoff_metadata = std::fs::symlink_metadata(&handoff_path)?;
    anyhow::ensure!(
        handoff_metadata.is_file()
            && !handoff_metadata.file_type().is_symlink()
            && handoff_metadata.len() <= 4096,
        "Interrupted QA correction precommit handoff is missing or invalid"
    );
    let handoff: QaCorrectionPrecommitHandoffV1 =
        serde_json::from_slice(&std::fs::read(handoff_path)?)?;
    let actual_parent = runner.git(&state.task_repository, &["rev-parse", "HEAD^"])?;
    let actual_tree = runner.git(&state.task_repository, &["rev-parse", "HEAD^{tree}"])?;
    anyhow::ensure!(
        handoff.schema_version == 1
            && handoff.lifecycle_task_uid == task.task_uid
            && handoff.planning_item_uid == state.task_uid.as_deref().unwrap_or_default()
            && handoff.approved_plan_sha256 == authorization.approved_plan_sha256
            && handoff.operator_decision_uid == authorization.operator_decision_uid
            && handoff.reviewed_head_sha == authorization.reviewed_head_sha
            && handoff.reviewed_diff_sha256 == authorization.reviewed_diff_sha256
            && handoff.parent_head_sha == authorization.reviewed_head_sha
            && handoff.authorization_sha256
                == format!(
                    "{:x}",
                    sha2::Sha256::digest(serde_json::to_vec(authorization)?)
                )
            && handoff.verified_report_sha256
                == format!("{:x}", sha2::Sha256::digest(&report_bytes))
            && precommit_commit_matches(
                &handoff.parent_head_sha,
                &handoff.expected_tree_sha,
                &actual_parent,
                &actual_tree,
            ),
        "Interrupted QA correction does not match its durable precommit tree and authorization"
    );
    let diff_path = dir.join("code-review-subject.patch");
    runner.git_to_file_bounded(
        &state.task_repository,
        &["diff", "--binary", &format!("{}...HEAD", state.base_commit)],
        &diff_path,
        crate::core::implementation::MAX_REVIEW_DIFF_BYTES,
    )?;
    let diff_sha256 = format!("{:x}", sha2::Sha256::digest(std::fs::read(diff_path)?));
    anyhow::ensure!(
        verified_handoff_is_changed(
            &authorization.reviewed_head_sha,
            &authorization.reviewed_diff_sha256,
            &actual_head,
            &diff_sha256,
        ),
        "Interrupted QA correction handoff does not contain a changed implementation diff"
    );
    crate::core::implementation::code_review::restore_qa_correction_author_identity(
        dir,
        task,
        state
            .task_uid
            .as_deref()
            .expect("validated planning item uid"),
        &actual_head,
        &report_bytes,
    )?;
    crate::artifacts::atomic_write_bytes(&dir.join("verified-report.json"), &report_bytes)?;
    let restored_author =
        crate::core::implementation::code_review::verified_qa_correction_author_identity(
            dir,
            &Implementation {
                verified_head: Some(actual_head.clone()),
                ..state.clone()
            },
        )?;
    anyhow::ensure!(
        restored_author.execution_id == handoff.author_execution_id
            && restored_author.session_id == handoff.author_session_id,
        "Interrupted QA correction author identity differs from its precommit binding"
    );
    state.verified_head = Some(actual_head.clone());
    state.task_repository_commits.insert(
        state.task_repository.to_string_lossy().into_owned(),
        actual_head,
    );
    state.detail = report.summary;
    state.status = ImplementationStatus::ReadyToPublish;
    save(dir, state)?;
    crate::core::implementation::lifecycle::record_implementation_finished(
        planning_store,
        state
            .task_uid
            .as_deref()
            .expect("validated planning item uid"),
        &diff_sha256,
    )?;
    let _ = std::fs::remove_file(report_path);
    Ok(true)
}

pub(super) fn verified_handoff_is_changed(
    authorized_head: &str,
    authorized_diff: &str,
    handoff_head: &str,
    handoff_diff: &str,
) -> bool {
    handoff_head != authorized_head && handoff_diff != authorized_diff
}

fn precommit_commit_matches(
    expected_parent: &str,
    expected_tree: &str,
    actual_parent: &str,
    actual_tree: &str,
) -> bool {
    expected_parent == actual_parent && expected_tree == actual_tree
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn precommit_handoff_requires_the_exact_parent_and_tree() {
        let parent = "a".repeat(40);
        let tree = "b".repeat(40);
        assert!(precommit_commit_matches(&parent, &tree, &parent, &tree));
        assert!(!precommit_commit_matches(
            &parent,
            &tree,
            &"c".repeat(40),
            &tree
        ));
        assert!(!precommit_commit_matches(
            &parent,
            &tree,
            &parent,
            &"d".repeat(40)
        ));
    }
}
