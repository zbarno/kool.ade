use super::*;
const REVIEW_POLICY_CONTEXT: &str = "Quoted application review policy: \"The ticket acceptance bullets and requirements matrix define the assigned task scope. The lifecycle-bound approved product reference is supplemental definitions and clarification only; it does not add sibling-task requirements. Runtime QA is a separate later application gate. Code review and repository checks do not complete or waive runtime QA.\"";
mod author_identity;
pub(super) mod evidence;
mod recovery;
pub(super) use author_identity::resolve_review_author;
pub(in crate::core::implementation) use author_identity::validate_review_retry_inputs;
pub(in crate::core::implementation) use author_identity::{
    clear_qa_correction_handoff, load_saved_verified_author_identity,
    persist_qa_correction_handoff, persist_verified_author_identity,
    restore_qa_correction_author_identity,
};
pub(in crate::core::implementation::code_review) use recovery::validate_author_report_binding;
pub(in crate::core::implementation) use recovery::validated_review_unable_retry_proof;

pub(super) struct ReviewInvocation<'a> {
    pub(super) planning_store: Option<&'a crate::artifacts::planning_store::PlanningStore>,
    pub(super) dir: &'a Path,
    pub(super) state: &'a Implementation,
    pub(super) lifecycle_task: Option<&'a crate::core::lifecycle::TaskRecord>,
    pub(super) harness: &'a dyn AiHarness,
    pub(super) runner: &'a Runner,
    pub(super) arbitration: Option<&'a CodeReviewArbitrationContext>,
    pub(super) arbitration_author: Option<&'a ReviewExecutionIdentity>,
}

pub(super) fn review_verified_inner(input: ReviewInvocation<'_>) -> anyhow::Result<()> {
    let ReviewInvocation {
        planning_store,
        dir,
        state,
        lifecycle_task,
        harness,
        runner,
        arbitration,
        arbitration_author: author_override,
    } = input;
    let head = state.verified_head.as_deref().ok_or_else(|| {
        anyhow::anyhow!("Independent code review is blocked: verified task head is missing")
    })?;
    let task_uid = state.task_uid.as_deref().ok_or_else(|| {
        anyhow::anyhow!("Independent code review is blocked: stable task identity is missing")
    })?;
    let feature_uid = state
        .ticket_text
        .lines()
        .find_map(|line| line.strip_prefix("Feature: "))
        .and_then(|value| {
            crate::core::workflow::feature_ids_in(value)
                .into_iter()
                .next()
        })
        .ok_or_else(|| {
            anyhow::anyhow!("Independent code review is blocked: feature identity is missing")
        })?;
    let spec = state
        .approved_specification
        .as_deref()
        .filter(|text| !text.trim().is_empty())
        .ok_or_else(|| {
            anyhow::anyhow!(
                "Independent code review is blocked: approved task specification is missing"
            )
        })?;
    let author = recovery::resolve_review_author_for_task(dir, head, harness, author_override)?;
    ensure_identity(&author, "author")?;
    anyhow::ensure!(
        git_head(runner, &state.task_repository)? == head,
        "Independent code review is blocked: task clone head changed after verification"
    );
    anyhow::ensure!(
        runner
            .git(&state.task_repository, &["status", "--porcelain"])?
            .trim()
            .is_empty(),
        "Independent code review is blocked: task clone has uncommitted changes outside the immutable diff"
    );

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
    let diff = fs::read(&diff_path)?;
    let diff_text = String::from_utf8(diff.clone()).map_err(|_| {
        anyhow::anyhow!(
            "Independent code review is blocked: complete diff is not UTF-8 review evidence"
        )
    })?;
    // A verified no-op task still receives an independent verdict. The empty
    // diff is itself the exact review subject; the CodeReviewer also sees the
    // approved criteria and validated test receipt before it can pass.
    let diff_hash = digest(&diff);
    if let Some(prior) = load_receipt(dir, task_uid)? {
        let pure_review_unable = prior.verdict.outcome
            == Some(crate::harness::prompt_catalog::ReviewOutcomeV1::ReviewUnable)
            && prior.verdict.findings.is_empty();
        if !pure_review_unable
            && same_code_failed_review_requires_manager_resolution(
                &prior,
                receipt::ReviewRetryEvidence {
                    base_sha: &state.base_commit,
                    head_sha: head,
                    diff_hash: &diff_hash,
                    subject_hash: &prior.subject_hash,
                    evidence_sha256: &prior.review_evidence_sha256,
                    evidence_ids: &[],
                    authorized_arbitration: arbitration.is_some(),
                },
            )
        {
            anyhow::bail!(
                "Independent code review did not pass; Manager resolution is required before retry. Findings are persisted in {}",
                dir.join(RECEIPT_FILE).display()
            );
        }
    }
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
        .collect::<Vec<_>>();
    let requirements = evidence::requirements(&state.ticket_text, task_uid);
    let approved_reference =
        super::super::verification::approved_reference::for_task(planning_store, state)?;
    let linked_subtask_ids = lifecycle_task
        .map(|task| task.subtask_uids.clone())
        .unwrap_or_default();
    let build_artifacts = lifecycle_task
        .and_then(|task| task.qa_execution.as_ref())
        .and_then(|qa| qa.request.as_ref())
        .map(|request| vec![request.build_artifact_sha256.clone()])
        .unwrap_or_default();
    let runtime_qa_receipt_ids = lifecycle_task
        .and_then(|task| task.runtime_qa.as_ref())
        .map(|receipt| vec![receipt.receipt_uid.clone()])
        .unwrap_or_default();
    let existing_review_attempt_ids = lifecycle_task
        .map(|task| {
            task.review_history
                .iter()
                .map(|receipt| receipt.receipt_uid.clone())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let approved_plan_hash = lifecycle_task
        .map(|task| task.approved_plan_sha256.clone())
        .unwrap_or_else(|| digest(spec.as_bytes()));
    let task_spec_revision = lifecycle_task
        .and_then(|task| task.task_spec_sha256.as_deref())
        .unwrap_or(&approved_plan_hash);
    let report = author_identity::load_bound_verified_report(dir, head, Some(&author))?;
    let app_verification = evidence::from_bound_report(task_uid, head, &report)?;
    let retry_evidence_hash = evidence::retry_evidence_hash(app_verification.as_ref())?;
    let repair_checklist = evidence::consumed_repair_checklist(
        planning_store,
        lifecycle_task,
        state.task_uid.as_deref(),
        &diff_hash,
    )?;
    let repair_checklist_hash = repair_checklist
        .as_ref()
        .map(|text| digest(text.as_bytes()));
    let report_evidence_summary = match &app_verification {
        Some(evidence) => serde_json::to_string(&serde_json::json!({
            "verified_task_head": head,
            "verified_report_sha256": digest(report.as_bytes()),
            "successful_commands": evidence.successful_commands.clone(),
            "successful_commands_sha256": evidence.successful_commands_sha256.clone(),
            "application_results": "The bound report records these application-validated successful commands.",
        }))?,
        None => serde_json::to_string(&serde_json::json!({
            "verified_task_head": head,
            "verified_report_sha256": digest(report.as_bytes()),
            "application_check_results": "Not present in a structured app report; worker narrative does not prove command success.",
        }))?,
    };
    let test_execution_receipts = vec![digest(report.as_bytes()), retry_evidence_hash.clone()];
    let subject = ReviewSubject {
        task_uid,
        feature_uid: &feature_uid,
        approved_plan_hash: &approved_plan_hash,
        task_spec_revision,
        task_clone_head_sha: head,
        base_sha: &state.base_commit,
        full_diff_hash: &diff_hash,
        linked_subtask_ids: &linked_subtask_ids,
        affected_paths: &paths,
        requirement_matrix: &requirements,
        test_execution_receipts: &test_execution_receipts,
        build_artifacts: &build_artifacts,
        runtime_qa_receipt_ids: &runtime_qa_receipt_ids,
        existing_review_attempt_ids: &existing_review_attempt_ids,
        repair_checklist_sha256: repair_checklist_hash.as_deref(),
    };
    let subject_hash = digest(&serde_json::to_vec(&subject)?);
    let app_verification = app_verification
        .as_ref()
        .map(|evidence| {
            serde_json::to_string(&serde_json::json!({
                "schema_version": 1,
                "review_subject_sha256": subject_hash.clone(),
                "evidence": evidence,
            }))
        })
        .transpose()?;
    let retry_evidence_ids = if app_verification.is_some() {
        vec!["application-verification-results-v1"]
    } else {
        Vec::new()
    };
    if let Some(receipt) = load_receipt(dir, task_uid)? {
        if receipt.subject_hash == subject_hash
            && receipt.diff_hash == diff_hash
            && receipt.feature_uid == feature_uid
            && receipt.base_sha == state.base_commit
            && receipt.head_sha == head
            && receipt.author_run_id == author.execution_id
            && receipt.author_session_id == author.session_id
            && uses_current_prompt(&receipt)
            && is_approved_verdict(&receipt.verdict)
        {
            return Ok(());
        }
        if same_code_failed_review_requires_manager_resolution(
            &receipt,
            receipt::ReviewRetryEvidence {
                base_sha: &state.base_commit,
                head_sha: head,
                diff_hash: &diff_hash,
                subject_hash: &subject_hash,
                evidence_sha256: &retry_evidence_hash,
                evidence_ids: &retry_evidence_ids,
                authorized_arbitration: arbitration.is_some(),
            },
        ) {
            anyhow::bail!(
                "Independent code review did not pass; Manager resolution is required before retry. Findings are persisted in {}",
                dir.join(RECEIPT_FILE).display()
            );
        }
    }

    let reviewer = ReviewExecutionIdentity {
        execution_id: uuid::Uuid::new_v4().hyphenated().to_string(),
        session_id: uuid::Uuid::new_v4().hyphenated().to_string(),
        runtime_qa_screenshot_review: None,
    };
    ensure_identity(&reviewer, "reviewer")?;
    anyhow::ensure!(
        reviewer.execution_id != author.execution_id && reviewer.session_id != author.session_id,
        "Independent code review is blocked: reviewer identity is not independent"
    );
    let (request, manifest, evidence_ids) = build_request(CodeReviewRequestInput {
        target: state.into(),
        feature_uid: &feature_uid,
        subject_hash: &subject_hash,
        approved_plan_hash: &approved_plan_hash,
        diff: &diff_text,
        spec,
        report: &report_evidence_summary,
        app_verification: app_verification.as_deref(),
        repair_checklist: repair_checklist.as_deref(),
        approved_reference: approved_reference.as_deref(),
        review_policy_context: Some(REVIEW_POLICY_CONTEXT),
        requirements: &requirements,
        subject_context: &serde_json::to_string(&subject)?,
        author: &author,
        reviewer: &reviewer,
        arbitration,
    })?;
    runner.update("Running independent read-only CodeReviewer on the frozen task diff…");
    let output = harness.execute_review(&request, &reviewer)?;
    let verdict = super::verdict::check(
        &output.final_text,
        &subject_hash,
        &evidence_ids,
        &requirements,
        &paths,
    )?;
    let receipt = CodeReviewReceiptV1 {
        schema_version: 1,
        task_uid: task_uid.to_owned(),
        feature_uid,
        subject_hash,
        diff_hash,
        base_sha: state.base_commit.clone(),
        head_sha: head.to_owned(),
        author_run_id: author.execution_id,
        author_session_id: author.session_id,
        reviewer_run_id: reviewer.execution_id,
        reviewer_session_id: reviewer.session_id,
        prompt: manifest,
        requirements,
        affected_paths: paths,
        evidence_ids: evidence_ids.into_iter().collect(),
        review_evidence_sha256: retry_evidence_hash,
        verdict,
    };
    validate_receipt(&receipt)?;
    crate::artifacts::atomic_write_bytes(
        &dir.join(RECEIPT_FILE),
        &serde_json::to_vec_pretty(&receipt)?,
    )?;
    if !is_approved_verdict(&receipt.verdict) {
        anyhow::bail!(
            "Independent code review found blocking issues; Manager resolution is required. Findings are persisted in {}",
            dir.join(RECEIPT_FILE).display()
        );
    }
    Ok(())
}
