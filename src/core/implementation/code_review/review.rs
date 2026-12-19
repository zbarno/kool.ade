use super::*;
const REVIEW_POLICY_CONTEXT: &str = "Quoted application review policy: \"The ticket acceptance bullets and requirements matrix define the assigned task scope. The lifecycle-bound approved product reference is supplemental definitions and clarification only; it does not add sibling-task requirements. Runtime QA is a separate later application gate. Code review and repository checks do not complete or waive runtime QA.\"";
mod approved_resume;
mod attempts;
mod author_identity;
pub(in crate::core::implementation) mod binding;
mod cache;
pub(in crate::core::implementation::code_review) mod checklist_binding;
pub(super) mod evidence;
mod outcome;
mod prepare;
mod recovery;
mod target;
pub(in crate::core::implementation::code_review) use approved_resume::verified_approved_resume_author;
pub(super) use author_identity::load_bound_verified_report;
pub(super) use author_identity::resolve_review_author;
pub(in crate::core::implementation) use author_identity::validate_review_retry_inputs;
pub(in crate::core::implementation) use author_identity::{
    clear_qa_correction_handoff, load_saved_verified_author_identity,
    persist_qa_correction_handoff, persist_verified_author_identity,
    restore_qa_correction_author_identity,
};
use outcome::verified_review_proof;
pub(in crate::core::implementation) use outcome::{VerifiedReviewOutcome, VerifiedReviewProof};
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
    pub(super) retry_proof: Option<&'a ReviewUnableRetryProof>,
}

pub(super) fn review_verified_inner(
    input: ReviewInvocation<'_>,
) -> anyhow::Result<VerifiedReviewOutcome> {
    let ReviewInvocation {
        planning_store,
        dir,
        state,
        lifecycle_task,
        harness,
        runner,
        arbitration,
        arbitration_author: author_override,
        retry_proof,
    } = input;
    let target = target::ReviewTarget::from_state(state)?;
    let target::ReviewTarget {
        head,
        task_uid,
        feature_id: feature_uid,
        specification: spec,
    } = target;
    if arbitration.is_some()
        && lifecycle_task
            .is_some_and(|task| task.repair_budget_exhausted() && !task.can_accept_repair_review())
    {
        anyhow::bail!(
            "Independent code review is blocked: the repair task has no remaining authorized review transition"
        );
    }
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

    let frozen_diff = subject::load_frozen_diff(dir, state, head, runner)?;
    // A verified no-op task still receives an independent verdict. The empty
    // diff is itself the exact review subject; the CodeReviewer also sees the
    // approved criteria and validated test receipt before it can pass.
    let diff_hash = frozen_diff.hash;
    let prior_receipt = load_receipt(dir, task_uid)?;
    let author =
        approved_resume::author_for_review_request(approved_resume::ReviewAuthorRequest {
            dir,
            head,
            task_uid,
            feature_id: &feature_uid,
            diff_hash: &diff_hash,
            lifecycle_task,
            prior_receipt: prior_receipt.as_ref(),
            retry_proof,
            harness,
            author_override,
        })?;
    let paths = frozen_diff.paths;
    let existing_review_attempt_ids = attempts::existing_review_attempt_ids(
        lifecycle_task,
        prior_receipt.as_ref(),
        &feature_uid,
        retry_proof,
    );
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
    let checklist_bindings = repair_checklist
        .as_ref()
        .map(|checklist| checklist_binding::report_bindings(&report, checklist))
        .transpose()?
        .unwrap_or_default();
    let checklist_test_bindings = if checklist_bindings.is_empty() {
        None
    } else {
        Some(serde_json::to_string(&checklist_bindings)?)
    };
    let requirements = evidence::requirements_with_checklist(
        &state.ticket_text,
        task_uid,
        repair_checklist.as_ref(),
    )?;
    let repair_checklist_hash = repair_checklist
        .as_ref()
        .map(|checklist| digest(checklist.text.as_bytes()));
    let lifecycle_binding = binding::ReviewLifecycleBinding::capture(
        planning_store,
        lifecycle_task,
        task_uid,
        report.as_bytes(),
        repair_checklist.as_ref(),
    )?;
    let report_evidence_summary = evidence::review_summary(
        head,
        &report,
        app_verification.as_ref(),
        &checklist_bindings,
    )?;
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
    let subject_hash = subject_sha256(&subject)?;
    let review_policy_context =
        evidence::review_policy_context(REVIEW_POLICY_CONTEXT, repair_checklist.as_ref());
    let app_verification_json = app_verification
        .as_ref()
        .map(|evidence| {
            serde_json::to_string(&serde_json::json!({
                "schema_version": 1,
                "review_subject_sha256": subject_hash.clone(),
                "evidence": evidence,
            }))
        })
        .transpose()?;
    let successful_commands = app_verification
        .as_ref()
        .map(|evidence| evidence.successful_commands.clone())
        .unwrap_or_default();
    let preparation = prepare::prepare_review(prepare::ReviewPreparationInput {
        dir,
        state,
        feature_uid: &feature_uid,
        approved_plan_hash: &approved_plan_hash,
        subject_hash: &subject_hash,
        diff_hash: &diff_hash,
        head,
        diff_text: &frozen_diff.text,
        spec,
        report_summary: &report_evidence_summary,
        app_verification: app_verification_json.as_deref(),
        repair_checklist: repair_checklist.as_ref(),
        checklist_test_bindings: checklist_test_bindings.as_deref(),
        approved_reference: approved_reference.as_deref(),
        review_policy_context: &review_policy_context,
        requirements: &requirements,
        paths: &paths,
        application_commands: &successful_commands,
        checklist_bindings: &checklist_bindings,
        subject_context: &serde_json::to_string(&subject)?,
        author: &author,
        lifecycle_task,
        prior_receipt: prior_receipt.as_ref(),
        retry_evidence_hash: &retry_evidence_hash,
        arbitration,
    })?;
    let prepared = match preparation {
        prepare::ReviewPreparation::Cached(mut outcome) => {
            outcome.proof.lifecycle_binding = Some(lifecycle_binding);
            return Ok(*outcome);
        }
        prepare::ReviewPreparation::Request(prepared) => prepared,
    };
    if prior_receipt.as_ref().is_some_and(|receipt| {
        is_approved_verdict(&receipt.verdict)
            && receipt.task_uid == task_uid
            && receipt.head_sha == head
            && receipt.diff_hash == diff_hash
    }) {
        anyhow::bail!(
            "approved CodeReviewer receipt matches this verified head and author but its current subject or lifecycle binding differs; refusing to rerun or overwrite the approval"
        );
    }
    let prepare::PreparedReviewRequest {
        request,
        manifest,
        evidence_ids,
        reviewer,
    } = *prepared;

    runner.update("Running independent read-only CodeReviewer on the frozen task diff…");
    let output = harness.execute_review(&request, &reviewer)?;
    let verdict = super::verdict::check(
        &output.final_text,
        &subject_hash,
        &evidence_ids,
        &requirements,
        &paths,
        super::verdict::ChecklistValidationContext {
            checklist_requirement_ids: repair_checklist
                .as_ref()
                .map(|checklist| checklist.requirement_ids.as_slice()),
            has_application_verification: app_verification.is_some(),
            paths: &paths,
            diff_text: &frozen_diff.text,
            report_summary: &report_evidence_summary,
            application_commands: &successful_commands,
            checklist_bindings: &checklist_bindings,
        },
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
    let receipt_bytes = serde_json::to_vec_pretty(&receipt)?;
    crate::artifacts::atomic_write_bytes(&dir.join(RECEIPT_FILE), &receipt_bytes)?;
    let mut proof = verified_review_proof(&receipt, &receipt_bytes);
    proof.lifecycle_binding = Some(lifecycle_binding);
    let verdict = if !is_approved_verdict(&receipt.verdict) {
        Err(anyhow::anyhow!(
            "Independent code review found blocking issues; Manager resolution is required. Findings are persisted in {}",
            dir.join(RECEIPT_FILE).display()
        ))
    } else {
        Ok(())
    };
    Ok(VerifiedReviewOutcome { proof, verdict })
}

pub(in crate::core::implementation::code_review) fn subject_sha256(
    subject: &subject::ReviewSubject<'_>,
) -> anyhow::Result<String> {
    Ok(digest(&serde_json::to_vec(subject)?))
}
