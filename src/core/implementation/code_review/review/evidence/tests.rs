use super::*;

fn rereview_fixture() -> (
    crate::core::lifecycle::TaskRecord,
    crate::core::lifecycle::ConsolidatedRepairAuthorizationV1,
) {
    use crate::core::lifecycle::{GateActor, GateDecision, GateReceipt, TaskPhase};
    let old_diff = "a".repeat(64);
    let new_diff = "b".repeat(64);
    let auth = crate::core::lifecycle::ConsolidatedRepairAuthorizationV1 {
        task_uid: "task-1".into(),
        approved_plan_sha256: "c".repeat(64),
        source_message_id: "message-1".into(),
        source_context_sha256: "d".repeat(64),
        direction_decision_uid: "decision-1".into(),
        direction_revision: 3,
        direction_created_at_unix_ms: 30,
        direction_sha256: "e".repeat(64),
        review_receipt_uid: "review-1".into(),
        review_subject_sha256: "f".repeat(64),
        review_diff_sha256: old_diff.clone(),
        reviewed_head_sha: "old-head".into(),
        blocking_finding_ids: vec!["finding-1".into()],
        authorized_at_revision: 4,
        consumed: true,
        prior_review_bindings: vec![],
    };
    let task = crate::core::lifecycle::TaskRecord {
        schema_version: 1,
        task_uid: "task-1".into(),
        feature_uid: "feature-1".into(),
        planning_item_uid: Some("planning-1".into()),
        task_spec_sha256: Some("1".repeat(64)),
        parent_task_uid: None,
        subtask_uids: vec![],
        dependency_task_uids: vec![],
        approved_requirement_ids: vec![],
        phase: TaskPhase::ReReview,
        revision: 5,
        approved_plan_sha256: auth.approved_plan_sha256.clone(),
        implementation_sha256: Some(new_diff),
        reviewed_code_head_sha: None,
        reviewed_code_subject_sha256: None,
        code_review: None,
        review_history: vec![GateReceipt {
            receipt_uid: auth.review_receipt_uid.clone(),
            subject_uid: "task-1".into(),
            subject_sha256: old_diff,
            actor: GateActor::IndependentReviewer,
            decision: GateDecision::ChangesRequested,
            recorded_at_unix_ms: 20,
            evidence_refs: vec![],
            prompt_sha256: None,
            prompt_manifest: None,
            reviewer_run_id: None,
            author_run_id: None,
            reviewer_session_id: None,
            author_session_id: None,
        }],
        repair_attempts: 1,
        consolidated_repair: Some(auth.clone()),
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
    (task, auth)
}

#[test]
fn rereview_checklist_evidence_accepts_new_diff_and_cleared_review_bindings() {
    let (task, auth) = rereview_fixture();
    assert!(repair_checklist_lifecycle_matches(
        &task,
        &auth,
        Some("planning-1"),
        &"b".repeat(64),
    ));
}

#[test]
fn rereview_checklist_evidence_rejects_stale_task_or_review_decision() {
    let (task, auth) = rereview_fixture();
    assert!(!repair_checklist_lifecycle_matches(
        &task,
        &auth,
        Some("stale-planning-uid"),
        &"b".repeat(64),
    ));
    let mut stale_decision = task.clone();
    stale_decision.review_history.last_mut().unwrap().decision =
        crate::core::lifecycle::GateDecision::Approved;
    assert!(!repair_checklist_lifecycle_matches(
        &stale_decision,
        &auth,
        Some("planning-1"),
        &"b".repeat(64),
    ));
}

fn complete_report(commands: Vec<String>) -> String {
    serde_json::json!({
        "status": "complete", "blocker_disposition": "none", "summary": "complete",
        "acceptance_criteria": [{"criterion":"Meet REQ-003", "evidence":"implemented"}],
        "verification": commands, "remaining": []
    })
    .to_string()
}

#[test]
fn plain_ticket_acceptance_bullets_keep_their_exact_scoped_ids() {
    let ticket = "## Internal notes\n- [ ] Do not treat as acceptance\n## Acceptance criteria\n- Meet REQ-003 in full\n- Keep the task local";
    assert_eq!(
        requirements(ticket, "runtime-task-id"),
        ["Meet REQ-003 in full", "Keep the task local"]
    );
}

#[test]
fn bound_report_supplies_the_complete_application_command_list() {
    let commands = vec![
        "fixture-command-a".into(),
        "fixture-command-b".into(),
        "fixture-command-c".into(),
        "fixture-command-d".into(),
        "fixture-command-e".into(),
        "fixture-command-f".into(),
    ];
    let report = complete_report(commands.clone());
    let evidence = from_bound_report("runtime-task-id", "verified-head", &report)
        .unwrap()
        .unwrap();
    assert_eq!(evidence.task_uid, "runtime-task-id");
    assert_eq!(evidence.verified_head, "verified-head");
    assert_eq!(evidence.successful_commands, commands);
    assert_eq!(evidence.report_sha256, digest(report.as_bytes()));
    assert!(evidence.successful_commands_sha256.len() == 64);
}

#[test]
fn retry_evidence_hash_changes_only_with_review_evidence() {
    let report = complete_report(vec!["cargo test".into()]);
    let evidence = from_bound_report("task", "head", &report).unwrap().unwrap();
    let same = retry_evidence_hash(Some(&evidence)).unwrap();
    let narrative_only = report.replace(
        "\"summary\":\"complete\"",
        "\"summary\":\"updated narrative\"",
    );
    let narrative_evidence = from_bound_report("task", "head", &narrative_only)
        .unwrap()
        .unwrap();
    assert_eq!(
        same,
        retry_evidence_hash(Some(&narrative_evidence)).unwrap()
    );
    let updated_commands = complete_report(vec!["cargo clippy".into()]);
    let updated_evidence = from_bound_report("task", "head", &updated_commands)
        .unwrap()
        .unwrap();
    let changed = retry_evidence_hash(Some(&updated_evidence)).unwrap();
    assert_eq!(same, retry_evidence_hash(Some(&evidence)).unwrap());
    assert_ne!(same, changed);
}

#[test]
fn legacy_unstructured_report_has_no_application_success_claims() {
    assert!(
        from_bound_report("task", "head", "legacy report text")
            .unwrap()
            .is_none()
    );
}
