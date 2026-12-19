use super::super::{CodeReviewReceiptV1, Runner, digest};
use crate::core::{implementation::Implementation, lifecycle::TaskRecord};

#[derive(Clone, Copy)]
pub(super) struct RejectedSubjectInput<'a> {
    pub(super) store: &'a crate::artifacts::planning_store::PlanningStore,
    pub(super) state: &'a Implementation,
    pub(super) task: &'a TaskRecord,
    pub(super) plan: &'a crate::core::lifecycle::CorrectivePlanV1,
    pub(super) authorization: &'a crate::core::lifecycle::ConsolidatedRepairAuthorizationV1,
    pub(super) current_authorization: &'a crate::core::lifecycle::ConsolidatedRepairAuthorizationV1,
    pub(super) active_plan: &'a crate::core::lifecycle::CorrectivePlanV1,
    pub(super) receipt: &'a CodeReviewReceiptV1,
    pub(super) report: &'a str,
    pub(super) runner: &'a Runner,
}

pub(super) fn verify_rejected_subject(
    input: RejectedSubjectInput<'_>,
) -> anyhow::Result<std::collections::BTreeMap<u8, String>> {
    let RejectedSubjectInput {
        store,
        state,
        task,
        plan,
        authorization,
        current_authorization,
        active_plan,
        receipt,
        report,
        runner,
    } = input;
    anyhow::ensure!(
        authorization.consumed
            && authorization.reviewed_head_sha == plan.rejected_head_sha
            && authorization.review_diff_sha256 == plan.rejected_diff_sha256
            && authorization.review_subject_sha256 == plan.rejected_subject_sha256,
        "rejected checklist plan is not bound to its consumed grant"
    );
    let direction = super::helpers::canonical_direction(
        store,
        task,
        authorization,
        plan,
        current_authorization,
        active_plan,
    )?;
    let checklist = super::super::review::evidence::validated_repair_checklist(
        task,
        authorization,
        &direction,
    )?
    .ok_or_else(|| anyhow::anyhow!("rejected review has no canonical repair checklist"))?;
    let parsed = crate::core::implementation::repair_checklist::parse(
        Some(&direction),
        Some(&direction.decision_uid),
    )?
    .ok_or_else(|| anyhow::anyhow!("rejected review checklist markers are missing"))?;

    let task_uid = state
        .task_uid
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!("reviewed task identity is missing"))?;
    let feature_uid = super::helpers::feature_uid(&state.ticket_text)
        .ok_or_else(|| anyhow::anyhow!("reviewed feature identity is missing"))?;
    anyhow::ensure!(
        receipt.task_uid == task_uid
            && receipt.feature_uid == feature_uid
            && receipt.base_sha == state.base_commit
            && receipt.head_sha == state.verified_head.as_deref().unwrap_or_default()
            && receipt.diff_hash == task.implementation_sha256.clone().unwrap_or_default(),
        "stored review receipt does not match the verified task"
    );
    let paths = runner
        .git(
            &state.task_repository,
            &[
                "diff",
                "--name-only",
                "-z",
                &format!("{}...{}", state.base_commit, receipt.head_sha),
            ],
        )?
        .split('\0')
        .filter(|path| !path.is_empty())
        .map(str::to_owned)
        .collect::<Vec<_>>();
    anyhow::ensure!(receipt.affected_paths == paths, "reviewed paths changed");
    let requirements = super::super::review::evidence::requirements_with_checklist(
        &state.ticket_text,
        task_uid,
        Some(&checklist),
    )?;
    anyhow::ensure!(
        receipt.requirements == requirements,
        "review requirements changed"
    );
    let app =
        super::super::review::evidence::from_bound_report(task_uid, &receipt.head_sha, report)?;
    let retry_hash = super::super::review::evidence::retry_evidence_hash(app.as_ref())?;
    anyhow::ensure!(
        receipt.review_evidence_sha256 == retry_hash,
        "review application evidence changed"
    );
    let report_hash = digest(report.as_bytes());
    let test_execution_receipts = vec![report_hash, retry_hash];
    let build_artifacts = task
        .qa_execution
        .as_ref()
        .and_then(|qa| qa.request.as_ref())
        .map(|request| vec![request.build_artifact_sha256.clone()])
        .unwrap_or_default();
    let runtime_qa_receipt_ids = task
        .runtime_qa
        .as_ref()
        .map(|qa| vec![qa.receipt_uid.clone()])
        .unwrap_or_default();
    let review_ids = task
        .review_history
        .get(..task.review_history.len().saturating_sub(1))
        .ok_or_else(|| anyhow::anyhow!("rejected review history is missing"))?
        .iter()
        .map(|gate| gate.receipt_uid.clone())
        .collect::<Vec<_>>();
    let approved_plan_hash = task.approved_plan_sha256.as_str();
    let task_spec_revision = task
        .task_spec_sha256
        .as_deref()
        .unwrap_or(approved_plan_hash);
    let checklist_hash = digest(checklist.text.as_bytes());
    let subject = super::super::subject::ReviewSubject {
        task_uid,
        feature_uid: &feature_uid,
        approved_plan_hash,
        task_spec_revision,
        task_clone_head_sha: &receipt.head_sha,
        base_sha: &state.base_commit,
        full_diff_hash: &receipt.diff_hash,
        linked_subtask_ids: &task.subtask_uids,
        affected_paths: &paths,
        requirement_matrix: &requirements,
        test_execution_receipts: &test_execution_receipts,
        build_artifacts: &build_artifacts,
        runtime_qa_receipt_ids: &runtime_qa_receipt_ids,
        existing_review_attempt_ids: &review_ids,
        repair_checklist_sha256: Some(&checklist_hash),
    };
    let subject_hash = super::super::review::subject_sha256(&subject)?;
    anyhow::ensure!(
        subject_hash == receipt.subject_hash
            && task.reviewed_code_subject_sha256.as_deref() == Some(subject_hash.as_str()),
        "rejected review subject is not the exact authenticated subject"
    );
    Ok(parsed.required_tests)
}

pub(super) fn aliases_for_plan(
    input: RejectedSubjectInput<'_>,
    expected: &std::collections::BTreeMap<String, String>,
) -> anyhow::Result<Vec<super::alias_proof::FailedChecklistAliasProof>> {
    let RejectedSubjectInput {
        state,
        plan,
        receipt,
        report,
        runner,
        ..
    } = input;
    if plan.failed_checklist.is_none() {
        return Ok(Vec::new());
    }
    let required = verify_rejected_subject(input)?;
    super::alias_proof::for_plan(
        plan,
        super::alias_proof::AliasProofInput {
            repo: &state.task_repository,
            base: &plan.rejected_head_sha,
            head: &receipt.head_sha,
            receipt,
            expected,
            required_test_by_item: &required,
            report,
            runner,
        },
    )
}

#[cfg(test)]
mod tests {
    use crate::core::implementation::code_review::subject::ReviewSubject;

    #[test]
    fn reviewed_subject_hash_rejects_test_receipt_substitution() {
        let tasks = Vec::new();
        let paths = vec!["src/reviewed.rs".to_owned()];
        let requirements = vec!["acceptance-1".to_owned()];
        let receipts = vec!["report-digest".to_owned(), "retry-digest".to_owned()];
        let artifacts = Vec::new();
        let qa_receipts = Vec::new();
        let review_ids = vec!["prior-review".to_owned()];
        let accepted_subject = ReviewSubject {
            task_uid: "synthetic-task",
            feature_uid: "synthetic-feature",
            approved_plan_hash: "approved-plan",
            task_spec_revision: "task-spec",
            task_clone_head_sha: "reviewed-head",
            base_sha: "base-head",
            full_diff_hash: "diff-digest",
            linked_subtask_ids: &tasks,
            affected_paths: &paths,
            requirement_matrix: &requirements,
            test_execution_receipts: &receipts,
            build_artifacts: &artifacts,
            runtime_qa_receipt_ids: &qa_receipts,
            existing_review_attempt_ids: &review_ids,
            repair_checklist_sha256: Some("checklist-digest"),
        };
        let accepted =
            crate::core::implementation::code_review::review::subject_sha256(&accepted_subject)
                .unwrap();
        let substituted = ["other-report-digest".to_owned(), receipts[1].clone()];
        let substituted_subject = ReviewSubject {
            test_execution_receipts: &substituted,
            ..accepted_subject
        };
        let substituted =
            crate::core::implementation::code_review::review::subject_sha256(&substituted_subject)
                .unwrap();
        assert_ne!(accepted, substituted);
    }
}
