use super::{corrective_candidate_replay_matches, repair_begin_event};
use crate::core::lifecycle::{
    ConsolidatedRepairAuthorizationV1, GateActor, GateDecision, GateReceipt, TaskEvent, TaskPhase,
    TaskRecord,
};

#[test]
fn commit_boundary_uses_only_the_claimed_lifecycle_review_binding() {
    let task_uid = "00000000-0000-4000-8000-000000000201";
    let plan = "a".repeat(64);
    let diff = "b".repeat(64);
    let subject = "c".repeat(64);
    let receipt = GateReceipt {
        receipt_uid: "00000000-0000-4000-8000-000000000202".into(),
        subject_uid: task_uid.into(),
        subject_sha256: diff.clone(),
        actor: GateActor::IndependentReviewer,
        decision: GateDecision::ChangesRequested,
        recorded_at_unix_ms: 10,
        evidence_refs: vec!["synthetic-review".into()],
        prompt_sha256: None,
        prompt_manifest: None,
        reviewer_run_id: Some("review-run".into()),
        author_run_id: Some("author-run".into()),
        reviewer_session_id: Some("review-session".into()),
        author_session_id: Some("author-session".into()),
    };
    let mut task = TaskRecord {
        schema_version: 1,
        task_uid: task_uid.into(),
        feature_uid: "00000000-0000-4000-8000-000000000203".into(),
        planning_item_uid: Some("00000000-0000-4000-8000-000000000204".into()),
        task_spec_sha256: Some("d".repeat(64)),
        parent_task_uid: None,
        subtask_uids: Vec::new(),
        dependency_task_uids: Vec::new(),
        approved_requirement_ids: vec!["REQ-1".into()],
        phase: TaskPhase::Repairing,
        revision: 4,
        approved_plan_sha256: plan.clone(),
        implementation_sha256: Some(diff.clone()),
        reviewed_code_head_sha: Some("e".repeat(40)),
        reviewed_code_subject_sha256: Some(subject.clone()),
        code_review: Some(receipt.clone()),
        review_history: vec![receipt.clone()],
        repair_attempts: 3,
        corrective_plan: None,
        consolidated_repair: Some(ConsolidatedRepairAuthorizationV1 {
            task_uid: task_uid.into(),
            approved_plan_sha256: plan,
            source_message_id: "synthetic-message".into(),
            source_context_sha256: "f".repeat(64),
            direction_decision_uid: "00000000-0000-4000-8000-000000000205".into(),
            direction_revision: 2,
            direction_created_at_unix_ms: 11,
            direction_sha256: "9".repeat(64),
            review_receipt_uid: receipt.receipt_uid,
            review_subject_sha256: subject,
            review_diff_sha256: diff,
            reviewed_head_sha: "e".repeat(40),
            blocking_finding_ids: vec!["finding-1".into()],
            authorized_at_revision: 2,
            consumed: true,
            prior_review_bindings: Vec::new(),
            corrective_plan: None,
        }),
        qa_correction_authorization: None,
        runtime_qa: None,
        qa_execution: None,
        spec_reconciliation: None,
        spec_reconciliation_blocker: None,
        spec_reconciliation_proposal_sha256: None,
        spec_reconciliation_spec_sha256: None,
        spec_reconciliation_proposal_json: None,
        pr_work_item_uid: None,
    };
    assert!(matches!(
        repair_begin_event(&task),
        TaskEvent::BeginConsolidatedRepair
    ));
    task.consolidated_repair
        .as_mut()
        .unwrap()
        .review_diff_sha256 = "8".repeat(64);
    assert!(matches!(repair_begin_event(&task), TaskEvent::BeginRepair));
    task.consolidated_repair = None;
    assert!(matches!(repair_begin_event(&task), TaskEvent::BeginRepair));
}

#[test]
fn corrective_candidate_replay_is_exact_and_requires_consumed_plan_re_review() {
    let candidate = "a".repeat(64);
    let exact = corrective_candidate_replay_matches(
        TaskPhase::ReReview,
        true,
        true,
        true,
        Some(&candidate),
        &candidate,
    );
    assert!(exact);
    assert!(!corrective_candidate_replay_matches(
        TaskPhase::ReReview,
        true,
        true,
        true,
        Some(&candidate),
        &"b".repeat(64),
    ));
    assert!(!corrective_candidate_replay_matches(
        TaskPhase::Running,
        true,
        true,
        true,
        Some(&candidate),
        &candidate,
    ));
    assert!(!corrective_candidate_replay_matches(
        TaskPhase::ReReview,
        true,
        false,
        true,
        Some(&candidate),
        &candidate,
    ));
}
