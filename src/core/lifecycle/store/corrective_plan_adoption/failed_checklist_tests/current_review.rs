use crate::core::{
    implementation::ManagerCodeReviewFindings,
    lifecycle::{
        ConsolidatedRepairAuthorizationV1, CorrectivePlanV1, FailedChecklistRemediationV1,
        GateActor, GateDecision, GateReceipt, TaskPhase, TaskRecord,
    },
};

#[test]
fn failed_checklist_matches_current_review_to_new_proposal_not_prior_plan() {
    let task_uid = super::id();
    let receipt_uid = super::id();
    let finding_id = "synthetic-current-finding".to_owned();
    let head = "2".repeat(40);
    let diff = "3".repeat(64);
    let subject = "4".repeat(64);
    let mut prior = base_plan();
    prior.rejected_receipt_uid = super::id();
    prior.rejected_head_sha = "5".repeat(40);
    prior.rejected_diff_sha256 = "6".repeat(64);
    prior.rejected_subject_sha256 = "7".repeat(64);
    prior.blocking_finding_ids = vec!["synthetic-prior-finding".into()];

    let mut proposal = base_plan();
    proposal.rejected_receipt_uid = receipt_uid.clone();
    proposal.rejected_head_sha = head.clone();
    proposal.rejected_diff_sha256 = diff.clone();
    proposal.rejected_subject_sha256 = subject.clone();
    proposal.blocking_finding_ids = vec![finding_id.clone()];
    proposal.failed_checklist = Some(Box::new(FailedChecklistRemediationV1 {
        prior_plan: Box::new(prior),
        prior_decision_uid: super::id(),
        rejected_receipt_uid: receipt_uid,
        rejected_head_sha: head.clone(),
        rejected_diff_sha256: diff.clone(),
        rejected_subject_sha256: subject.clone(),
        blocking_finding_ids: vec![finding_id.clone()],
        review_receipt_sha256: "8".repeat(64),
        revised_decision_uid: super::id(),
        revised_direction_text: "synthetic direction".into(),
        prior_item_uids: Vec::new(),
        failed_item_indexes: Vec::new(),
        bindings: Vec::new(),
    }));
    let mut task = task_for_current_rejection(
        task_uid.clone(),
        proposal.rejected_receipt_uid.clone(),
        head,
        diff,
        subject,
    );
    task.planning_item_uid = Some("synthetic-planning-item".into());
    let summary = summary_for_finding("synthetic-planning-item", &finding_id);

    super::super::evidence::validate_current_findings(
        &summary,
        &proposal,
        &task,
        "synthetic-planning-item",
    )
    .unwrap();
}

pub(crate) fn task_for_current_rejection(
    task_uid: String,
    receipt_uid: String,
    head: String,
    diff: String,
    subject: String,
) -> TaskRecord {
    TaskRecord {
        schema_version: 1,
        task_uid: task_uid.clone(),
        feature_uid: super::id(),
        planning_item_uid: Some("synthetic-planning-item".into()),
        task_spec_sha256: Some("a".repeat(64)),
        parent_task_uid: None,
        subtask_uids: Vec::new(),
        dependency_task_uids: Vec::new(),
        approved_requirement_ids: Vec::new(),
        phase: TaskPhase::Repairing,
        revision: 1,
        approved_plan_sha256: "b".repeat(64),
        implementation_sha256: None,
        reviewed_code_head_sha: Some(head),
        reviewed_code_subject_sha256: Some(subject),
        code_review: Some(GateReceipt {
            receipt_uid,
            subject_uid: task_uid,
            subject_sha256: diff,
            actor: GateActor::IndependentReviewer,
            decision: GateDecision::ChangesRequested,
            recorded_at_unix_ms: 1,
            evidence_refs: Vec::new(),
            prompt_sha256: None,
            prompt_manifest: None,
            reviewer_run_id: None,
            author_run_id: None,
            reviewer_session_id: None,
            author_session_id: None,
        }),
        review_history: Vec::new(),
        repair_attempts: 3,
        consolidated_repair: None,
        corrective_plan: None,
        qa_correction_authorization: None,
        runtime_qa: None,
        qa_execution: None,
        spec_reconciliation: None,
        spec_reconciliation_blocker: None,
        spec_reconciliation_proposal_sha256: None,
        spec_reconciliation_spec_sha256: None,
        spec_reconciliation_proposal_json: None,
        pr_work_item_uid: None,
    }
}

pub(crate) fn summary_for_finding(task_uid: &str, finding_id: &str) -> ManagerCodeReviewFindings {
    ManagerCodeReviewFindings {
        task_uid: task_uid.into(),
        subject_hash: "4".repeat(64),
        diff_hash: "3".repeat(64),
        head_sha: "2".repeat(40),
        prompt_hash: "5".repeat(64),
        reviewer_run_id: "synthetic-reviewer-run".into(),
        reviewer_session_id: "synthetic-reviewer-session".into(),
        author_run_id: "synthetic-author-run".into(),
        author_session_id: "synthetic-author-session".into(),
        pass: false,
        outcome: None,
        coverage: Vec::new(),
        untested: Vec::new(),
        examined_files: Vec::new(),
        tested_evidence_ids: Vec::new(),
        unexamined_areas: Vec::new(),
        findings: vec![crate::harness::prompt_catalog::ReviewFindingV1 {
            id: finding_id.into(),
            requirement: "synthetic requirement".into(),
            severity: crate::harness::prompt_catalog::Severity::High,
            kind: crate::harness::prompt_catalog::FindingKind::Correctness,
            scope: Some(crate::harness::prompt_catalog::FindingScopeV1::Blocking),
            location: "src/example.rs:1".into(),
            location_detail: None,
            evidence: Vec::new(),
            repro: None,
            proposed_correction: "Synthetic correction".into(),
            rationale: String::new(),
            affected_requirement_ids: Vec::new(),
            suggested_action: None,
        }],
    }
}

fn base_plan() -> CorrectivePlanV1 {
    CorrectivePlanV1 {
        decision_uid: super::id(),
        source_message_id: "synthetic-message".into(),
        source_context_sha256: "a".repeat(64),
        direction_sha256: "b".repeat(64),
        task_spec_sha256: "c".repeat(64),
        approved_plan_sha256: "d".repeat(64),
        rejected_head_sha: "1".repeat(40),
        rejected_diff_sha256: "e".repeat(64),
        rejected_subject_sha256: "f".repeat(64),
        rejected_receipt_uid: super::id(),
        blocking_finding_ids: vec!["synthetic-finding".into()],
        prior_review_bindings: Vec::new(),
        prior_grant: ConsolidatedRepairAuthorizationV1 {
            task_uid: super::id(),
            approved_plan_sha256: "d".repeat(64),
            source_message_id: "synthetic-prior-message".into(),
            source_context_sha256: "a".repeat(64),
            direction_decision_uid: super::id(),
            direction_revision: 1,
            direction_created_at_unix_ms: 1,
            direction_sha256: "b".repeat(64),
            review_receipt_uid: super::id(),
            review_subject_sha256: "f".repeat(64),
            review_diff_sha256: "e".repeat(64),
            reviewed_head_sha: "2".repeat(40),
            blocking_finding_ids: vec!["synthetic-finding".into()],
            authorized_at_revision: 1,
            consumed: true,
            prior_review_bindings: Vec::new(),
            corrective_plan: None,
        },
        items: Vec::new(),
        failed_checklist: None,
    }
}
