use super::*;

#[test]
fn scoped_repair_accepts_distinct_subject_and_gate_diff_digests_only_for_exact_reviewer() {
    use crate::core::lifecycle::{GateActor, GateDecision, GateReceipt, TaskRecord};
    use crate::core::planning_work::CodeReviewFindingDispositionV1;

    let lifecycle_task_uid = "00000000-0000-4000-8000-000000000001";
    let planning_item_uid = "00000000-0000-4000-8000-000000000005";
    let subject = "a".repeat(64);
    let diff = "b".repeat(64);
    let head = "c".repeat(40);
    let mut task = TaskRecord {
        schema_version: 1,
        task_uid: lifecycle_task_uid.into(),
        feature_uid: "00000000-0000-4000-8000-000000000002".into(),
        planning_item_uid: Some(planning_item_uid.into()),
        task_spec_sha256: None,
        parent_task_uid: None,
        subtask_uids: Vec::new(),
        dependency_task_uids: Vec::new(),
        approved_requirement_ids: Vec::new(),
        phase: TaskPhase::Repairing,
        revision: 1,
        approved_plan_sha256: "d".repeat(64),
        implementation_sha256: Some(diff.clone()),
        reviewed_code_head_sha: Some(head.clone()),
        reviewed_code_subject_sha256: Some(subject.clone()),
        code_review: Some(GateReceipt {
            receipt_uid: "00000000-0000-4000-8000-000000000003".into(),
            subject_uid: lifecycle_task_uid.into(),
            subject_sha256: diff.clone(),
            actor: GateActor::IndependentReviewer,
            decision: GateDecision::ChangesRequested,
            recorded_at_unix_ms: 1,
            evidence_refs: vec!["evidence".into()],
            prompt_sha256: None,
            prompt_manifest: None,
            reviewer_run_id: Some("review-run".into()),
            author_run_id: Some("author-run".into()),
            reviewer_session_id: Some("review-session".into()),
            author_session_id: Some("author-session".into()),
        }),
        review_history: Vec::new(),
        repair_attempts: 0,
        runtime_qa: None,
        qa_execution: None,
        spec_reconciliation: None,
        spec_reconciliation_blocker: None,
        spec_reconciliation_proposal_sha256: None,
        spec_reconciliation_spec_sha256: None,
        spec_reconciliation_proposal_json: None,
        pr_work_item_uid: None,
    };
    let disposition = CodeReviewFindingDispositionV1 {
        finding_id: "finding-1".into(),
        subject_hash: subject.clone(),
        scope: Some(FindingScopeV1::Blocking),
        finding_fingerprint: Some("e".repeat(64)),
        occurrence_count: 1,
        arbitration_attempts: 0,
        status: CodeReviewDispositionStatusV1::AssignedRepair,
        decision_reason: "Repair this current blocking finding.".into(),
        owner_work_id: "00000000-0000-4000-8000-000000000004".into(),
        evidence_ref: "code-review-finding:0123456789abcdef01234567".into(),
    };
    let summary = implementation::ManagerCodeReviewFindings {
        task_uid: planning_item_uid.into(),
        subject_hash: subject,
        diff_hash: diff,
        head_sha: head.clone(),
        prompt_hash: "f".repeat(64),
        reviewer_run_id: "review-run".into(),
        reviewer_session_id: "review-session".into(),
        author_run_id: "author-run".into(),
        author_session_id: "author-session".into(),
        pass: false,
        outcome: None,
        coverage: Vec::new(),
        untested: Vec::new(),
        examined_files: Vec::new(),
        tested_evidence_ids: Vec::new(),
        unexamined_areas: Vec::new(),
        findings: Vec::new(),
    };

    assert!(task_review_matches_repair(&task, &disposition, &head));
    assert!(receipt_matches_repair(&task, &summary, &disposition, &head));

    task.code_review.as_mut().unwrap().reviewer_session_id = Some("stale-session".into());
    assert!(!receipt_matches_repair(
        &task,
        &summary,
        &disposition,
        &head
    ));
    task.code_review.as_mut().unwrap().reviewer_session_id = Some("review-session".into());
    task.code_review.as_mut().unwrap().author_run_id = Some("stale-author-run".into());
    assert!(!receipt_matches_repair(
        &task,
        &summary,
        &disposition,
        &head
    ));
    task.code_review.as_mut().unwrap().author_run_id = Some("author-run".into());
    task.code_review.as_mut().unwrap().author_session_id = Some("stale-author-session".into());
    assert!(!receipt_matches_repair(
        &task,
        &summary,
        &disposition,
        &head
    ));
    task.code_review.as_mut().unwrap().author_session_id = Some("author-session".into());
    task.code_review.as_mut().unwrap().subject_uid = summary.task_uid.clone();
    assert!(!receipt_matches_repair(
        &task,
        &summary,
        &disposition,
        &head
    ));
    task.code_review.as_mut().unwrap().subject_uid = lifecycle_task_uid.into();
    task.planning_item_uid = Some("00000000-0000-4000-8000-000000000099".into());
    assert!(!receipt_matches_repair(
        &task,
        &summary,
        &disposition,
        &head
    ));
}
