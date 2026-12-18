use super::*;
use sha2::Digest as _;
mod corrective;
mod lifecycle;

pub(in crate::core::implementation::verification) struct VerifiedCommitBinding<'a> {
    pub(in crate::core::implementation::verification) head: &'a str,
    pub(in crate::core::implementation::verification) correction_baseline: Option<&'a str>,
    pub(in crate::core::implementation::verification) qa_correction_author:
        Option<&'a crate::harness::ReviewExecutionIdentity>,
    pub(in crate::core::implementation::verification) corrective_author:
        Option<&'a crate::harness::ReviewExecutionIdentity>,
}

#[derive(serde::Serialize, serde::Deserialize)]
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

pub(super) fn finalize_verified(
    planning_store: Option<&crate::artifacts::planning_store::PlanningStore>,
    dir: &Path,
    state: &mut Implementation,
    runner: &Runner,
    report: Report,
    binding: VerifiedCommitBinding<'_>,
) -> anyhow::Result<()> {
    let VerifiedCommitBinding {
        head,
        correction_baseline,
        qa_correction_author,
        corrective_author,
    } = binding;
    anyhow::ensure!(
        runner.git(&state.task_repository, &["rev-parse", "HEAD"])? == head,
        "Agent changed commit history; refusing a non-atomic task commit"
    );
    let qa_correction_task = if let Some(planning_store) = planning_store
        && let Some(task_uid) = state.task_uid.as_deref()
        && let Some(task) = crate::core::lifecycle::LifecycleStore::new(planning_store)
            .task_for_planning_item(task_uid)?
        && task.phase == crate::core::lifecycle::TaskPhase::Running
        && task.has_active_qa_correction()
    {
        Some(task)
    } else {
        None
    };
    let qa_correction_report_bytes = if let Some(task) = qa_correction_task.as_ref() {
        let author = qa_correction_author.ok_or_else(|| {
            anyhow::anyhow!(
                "QA correction cannot advance without its original implementation author identity"
            )
        })?;
        let bytes = serde_json::to_vec_pretty(&report)?;
        persist_pending_qa_report(dir, &bytes)?;
        crate::core::implementation::code_review::persist_qa_correction_handoff(
            dir,
            task,
            state
                .task_uid
                .as_deref()
                .expect("validated planning item uid"),
            &bytes,
            author,
        )?;
        Some(bytes)
    } else {
        None
    };
    initial_reconciliation::support::generated::stage_task(runner, state, dir)?;
    ensure_correction_has_changes(runner, &state.task_repository, correction_baseline)?;
    let precommit_handoff = if let Some(task) = qa_correction_task.as_ref() {
        let authorization = task
            .qa_correction_authorization
            .as_ref()
            .expect("QA correction task has authorization");
        let author = qa_correction_author.expect("QA author was validated before staging");
        let report_bytes = qa_correction_report_bytes
            .as_deref()
            .expect("QA report was persisted before staging");
        anyhow::ensure!(
            head == authorization.reviewed_head_sha,
            "QA correction commit parent differs from its approved reviewed head"
        );
        let handoff = QaCorrectionPrecommitHandoffV1 {
            schema_version: 1,
            lifecycle_task_uid: task.task_uid.clone(),
            planning_item_uid: state.task_uid.clone().expect("validated planning item uid"),
            approved_plan_sha256: authorization.approved_plan_sha256.clone(),
            operator_decision_uid: authorization.operator_decision_uid.clone(),
            reviewed_head_sha: authorization.reviewed_head_sha.clone(),
            reviewed_diff_sha256: authorization.reviewed_diff_sha256.clone(),
            authorization_sha256: format!(
                "{:x}",
                sha2::Sha256::digest(serde_json::to_vec(authorization)?)
            ),
            parent_head_sha: head.to_owned(),
            expected_tree_sha: runner.git(&state.task_repository, &["write-tree"])?,
            verified_report_sha256: format!("{:x}", sha2::Sha256::digest(report_bytes)),
            author_execution_id: author.execution_id.clone(),
            author_session_id: author.session_id.clone(),
        };
        let bytes = serde_json::to_vec(&handoff)?;
        anyhow::ensure!(
            bytes.len() <= 4096,
            "QA correction handoff exceeds its storage limit"
        );
        crate::artifacts::atomic_write_bytes(
            &dir.join(QA_CORRECTION_PRECOMMIT_HANDOFF_FILE),
            &bytes,
        )?;
        Some(handoff)
    } else {
        None
    };
    if !runner
        .git(&state.task_repository, &["diff", "--cached", "--name-only"])?
        .is_empty()
    {
        runner.git(
            &state.task_repository,
            &[
                "commit",
                "-m",
                &format!("Implement {}", title(&state.ticket_text)),
            ],
        )?;
    }
    anyhow::ensure!(
        initial_reconciliation::support::generated::clean(runner, state, dir)?,
        "Task repository is not clean after verification and commit; resume to review"
    );
    let changed_paths = runner.git(
        &state.task_repository,
        &[
            "diff",
            "--name-only",
            &format!("{}...HEAD", state.base_commit),
        ],
    )?;
    if changed_paths.is_empty() && !permits_evidence_only_completion(&state.ticket_text) {
        return Err(anyhow::Error::new(status::FailureCause(Failure::new(
            FailureKind::NoImplementationChanges,
            RecoveryDisposition::ExplicitResume,
            "No implementation changes relative to the starting commit; no PR created",
        ))));
    }
    if qa_correction_task.is_some() {
        let author = qa_correction_author.expect("QA author was validated before committing");
        let handoff = precommit_handoff.as_ref().expect("QA precommit receipt");
        let actual_head = runner.git(&state.task_repository, &["rev-parse", "HEAD"])?;
        anyhow::ensure!(
            precommit_commit_matches(
                &handoff.parent_head_sha,
                &handoff.expected_tree_sha,
                &runner.git(&state.task_repository, &["rev-parse", "HEAD^"])?,
                &runner.git(&state.task_repository, &["rev-parse", "HEAD^{tree}"])?,
            ),
            "Committed QA correction differs from its durable precommit handoff"
        );
        state.verified_head = Some(actual_head);
        let verified_head = state.verified_head.as_deref().expect("head was assigned");
        let report_bytes = qa_correction_report_bytes
            .as_deref()
            .expect("QA report was persisted before committing");
        crate::artifacts::atomic_write_bytes(&dir.join("verified-report.json"), report_bytes)?;
        crate::core::implementation::code_review::persist_qa_correction_author_identity(
            dir,
            verified_head,
            report_bytes,
            author,
        )?;
        state.task_repository_commits.insert(
            state.task_repository.to_string_lossy().into_owned(),
            verified_head.to_owned(),
        );
        state.detail = report.summary.clone();
        crate::artifacts::atomic_write(&dir.join("pr-body.md"), &pr_body(state, &report))?;
        state.status = ImplementationStatus::ReadyToPublish;
        save(dir, state)?;

        let diff_path = dir.join("code-review-subject.patch");
        runner.git_to_file_bounded(
            &state.task_repository,
            &["diff", "--binary", &format!("{}...HEAD", state.base_commit)],
            &diff_path,
            super::MAX_REVIEW_DIFF_BYTES,
        )?;
        let diff_sha256 = format!("{:x}", sha2::Sha256::digest(std::fs::read(diff_path)?));
        super::super::lifecycle::record_implementation_finished(
            planning_store.expect("QA correction requires a planning store"),
            state
                .task_uid
                .as_deref()
                .expect("validated planning item uid"),
            &diff_sha256,
        )?;
        crate::core::implementation::code_review::clear_qa_correction_handoff(dir)?;
        std::fs::remove_file(dir.join(QA_CORRECTION_PRECOMMIT_HANDOFF_FILE))?;
        std::fs::remove_file(dir.join(QA_CORRECTION_PENDING_REPORT_FILE))?;
        return Ok(());
    }
    state.verified_head = Some(runner.git(&state.task_repository, &["rev-parse", "HEAD"])?);
    let lifecycle_diff_sha256 =
        lifecycle::candidate_diff_sha256(planning_store, dir, state, runner)?;
    state.task_repository_commits.insert(
        state.task_repository.to_string_lossy().into_owned(),
        state.verified_head.clone().unwrap(),
    );
    state.detail = report.summary.clone();
    if changed_paths.is_empty() {
        // An evidence-only ticket completes at its unchanged immutable base.
        state.merged_commit = state.verified_head.clone();
        state.status = ImplementationStatus::Completed;
        persist_verified_candidate(dir, state, &report)?;
        lifecycle::record_implementation_finished(
            planning_store,
            state.task_uid.as_deref(),
            lifecycle_diff_sha256.as_deref(),
        )?;
        return Ok(());
    }
    state.status = ImplementationStatus::ReadyToPublish;
    corrective::persist_author_if_required(planning_store, dir, state, &report, corrective_author)?;
    persist_verified_candidate(dir, state, &report)?;
    lifecycle::record_implementation_finished(
        planning_store,
        state.task_uid.as_deref(),
        lifecycle_diff_sha256.as_deref(),
    )?;
    Ok(())
}

fn persist_verified_candidate(
    dir: &Path,
    state: &Implementation,
    report: &Report,
) -> anyhow::Result<()> {
    crate::artifacts::atomic_write(
        &dir.join("verified-report.json"),
        &serde_json::to_string_pretty(report)?,
    )?;
    crate::artifacts::atomic_write(&dir.join("pr-body.md"), &pr_body(state, report))?;
    save(dir, state)
}

fn precommit_commit_matches(
    expected_parent: &str,
    expected_tree: &str,
    actual_parent: &str,
    actual_tree: &str,
) -> bool {
    expected_parent == actual_parent && expected_tree == actual_tree
}

fn ensure_correction_has_changes(
    runner: &Runner,
    repository: &Path,
    correction_baseline: Option<&str>,
) -> anyhow::Result<()> {
    let Some(baseline) = correction_baseline else {
        return Ok(());
    };
    let current_head = runner.git(repository, &["rev-parse", "HEAD"])?;
    let staged = runner.git(repository, &["diff", "--cached", "--name-only", "-z"])?;
    validate_correction_changes(baseline, &current_head, &staged)
}

fn validate_correction_changes(
    baseline: &str,
    current_head: &str,
    staged_paths: &str,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        current_head != baseline || !staged_paths.trim().is_empty(),
        "Author correction produced no implementation edits; the previously verified report and lifecycle evidence were preserved"
    );
    Ok(())
}

fn persist_pending_qa_report(dir: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    crate::artifacts::atomic_write_bytes(&dir.join(QA_CORRECTION_PENDING_REPORT_FILE), bytes)
}

#[cfg(test)]
#[path = "commit/tests.rs"]
mod tests;
