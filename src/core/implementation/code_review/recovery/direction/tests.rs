use super::*;

#[test]
fn explicit_direction_must_postdate_the_review_it_resolves() {
    assert!(is_newer_direction(101, 100));
    assert!(!is_newer_direction(100, 100));
    assert!(!is_newer_direction(99, 100));
}

#[test]
fn root_decision_bundle_checks_task_identity_cycle_and_latest_uid() {
    use crate::core::planning_work::{TaskDecisionRecordV1, Work};
    use sha2::Digest as _;

    let root_uid = "00000000-0000-4000-8000-000000000001";
    let task_uid = "00000000-0000-4000-8000-000000000099";
    let decision_uid = "00000000-0000-4000-8000-000000000003";
    let mut root = Work::new("root".into(), "root".into(), "root".into(), String::new());
    root.uid = root_uid.into();
    root.task_intent_uid = Some(root_uid.into());
    let decision = TaskDecisionRecordV1 {
        schema_version: 1,
        decision_uid: decision_uid.into(),
        task_uid: task_uid.into(),
        task_intent_uid: root_uid.into(),
        task_intent_cycle_uid: None,
        feature_uid: "00000000-0000-4000-8000-000000000004".into(),
        task_spec_sha256: "a".repeat(64),
        approved_plan_sha256: "b".repeat(64),
        source_message_id: "message-1".into(),
        source_context_sha256: "c".repeat(64),
        source: crate::core::planning_work::TaskDecisionSourceV1::ExplicitImplementationDirection,
        authority: crate::core::lifecycle::GateActor::User,
        authorization_receipt: crate::core::planning_work::TaskDecisionAuthorityReceiptV1 {
            schema_version: 1,
            receipt_uid: "00000000-0000-4000-8000-000000000005".into(),
            task_uid: task_uid.into(),
            task_intent_uid: root_uid.into(),
            feature_uid: "00000000-0000-4000-8000-000000000004".into(),
            task_spec_sha256: "a".repeat(64),
            approved_plan_sha256: "b".repeat(64),
            source_context_sha256: "c".repeat(64),
            source_message_id: "message-1".into(),
            subject_sha256: format!("{:x}", sha2::Sha256::digest(b"direction")),
            recorded_at_unix_ms: 101,
        },
        affected_requirement_ids: Vec::new(),
        created_at_unix_ms: 101,
        created_revision: 1,
        status: crate::core::planning_work::TaskDecisionStatusV1::Active,
        text: "direction".into(),
    };
    root.task_decisions = vec![decision.clone()];
    let mut child = Work::new(
        "child".into(),
        "child".into(),
        "child".into(),
        String::new(),
    );
    child.parent_uid = Some(root_uid.into());
    child.task_intent_uid = Some(root_uid.into());
    child.task_decisions = vec![decision.clone()];
    let lifecycle_task_uid = "00000000-0000-4000-8000-000000000099";
    let task = task_record(lifecycle_task_uid, &decision.feature_uid);

    assert_eq!(
        direction_root(&[root.clone(), child.clone()], decision_uid)
            .unwrap()
            .uid,
        root_uid
    );
    assert!(validated_latest_direction(&root, &task, decision_uid, 100).unwrap());
    assert!(
        !validated_latest_direction(&root, &task, "00000000-0000-4000-8000-000000000099", 100)
            .unwrap()
    );
    assert!(!validated_latest_direction(&root, &task, decision_uid, 101).unwrap());

    let mut wrong_task = task.clone();
    wrong_task.task_uid = "00000000-0000-4000-8000-000000000088".into();
    assert!(!validated_latest_direction(&root, &wrong_task, decision_uid, 100).unwrap());

    let mut wrong_cycle = root.clone();
    wrong_cycle.task_intent_cycle_uid = Some("00000000-0000-4000-8000-000000000008".into());
    assert!(validated_latest_direction(&wrong_cycle, &task, decision_uid, 100).is_err());

    let mut unauthorized = root.clone();
    unauthorized.task_decisions[0].authority = crate::core::lifecycle::GateActor::ApplicationPolicy;
    assert!(validated_latest_direction(&unauthorized, &task, decision_uid, 100).is_err());

    let mut revoked = root.clone();
    revoked.task_decisions[0].status = crate::core::planning_work::TaskDecisionStatusV1::Revoked;
    assert!(!validated_latest_direction(&revoked, &task, decision_uid, 100).unwrap());

    assert!(direction_root(&[child], decision_uid).is_none());
}

#[test]
fn review_receipt_uses_planning_item_uid_and_matches_current_subject() {
    let mut receipt = crate::core::implementation::code_review::tests::receipt();
    let planning_item_uid = "00000000-0000-4000-8000-000000000002";
    let lifecycle_task_uid = "00000000-0000-4000-8000-000000000099";
    let lifecycle_feature_uid = "00000000-0000-4000-8000-000000000088";
    receipt.task_uid = planning_item_uid.into();
    receipt.feature_uid = "F1".into();
    receipt.verdict.pass = false;
    receipt.verdict.outcome = Some(crate::harness::prompt_catalog::ReviewOutcomeV1::ReviewUnable);
    receipt.verdict.tested_evidence_ids.clear();
    receipt.verdict.unexamined_areas = vec!["Independent review could not complete".into()];
    receipt.verdict.coverage[0].status = crate::harness::prompt_catalog::CoverageStatus::Untested;
    receipt.verdict.coverage[0].evidence.clear();
    receipt.verdict.untested = vec!["AC-1".into()];
    super::super::super::validate_receipt(&receipt).unwrap();

    let mut task = task_record(lifecycle_task_uid, lifecycle_feature_uid);
    task.planning_item_uid = Some(planning_item_uid.into());
    task.implementation_sha256 = Some(receipt.diff_hash.clone());
    task.reviewed_code_head_sha = Some(receipt.head_sha.clone());
    task.reviewed_code_subject_sha256 = Some(receipt.subject_hash.clone());
    let gate = task.code_review.as_mut().unwrap();
    gate.subject_sha256 = receipt.diff_hash.clone();
    gate.author_run_id = Some(receipt.author_run_id.clone());
    gate.author_session_id = Some(receipt.author_session_id.clone());
    gate.reviewer_run_id = Some(receipt.reviewer_run_id.clone());
    gate.reviewer_session_id = Some(receipt.reviewer_session_id.clone());

    assert!(receipt_matches_reviewed_candidate(
        &receipt,
        planning_item_uid,
        "F1",
        Some(receipt.head_sha.as_str()),
        &task,
    ));
    assert!(!receipt_matches_reviewed_candidate(
        &receipt,
        lifecycle_task_uid,
        "F1",
        Some(receipt.head_sha.as_str()),
        &task,
    ));
    assert!(!receipt_matches_reviewed_candidate(
        &receipt,
        planning_item_uid,
        "F1",
        Some("different-head"),
        &task,
    ));
}

#[test]
fn receipt_feature_identity_uses_review_ticket_semantics() {
    assert_eq!(
        ticket_feature_uid("# Task\n\nFeature: F1\n"),
        Some("F1".into())
    );
    assert_eq!(
        ticket_feature_uid("Feature: Feature F23"),
        Some("F23".into())
    );
    assert_eq!(ticket_feature_uid("No feature line"), None);
}

fn task_record(task_uid: &str, feature_uid: &str) -> crate::core::lifecycle::TaskRecord {
    use crate::core::lifecycle::{GateActor, GateDecision, GateReceipt, TaskPhase, TaskRecord};
    TaskRecord {
        schema_version: 1,
        task_uid: task_uid.into(),
        feature_uid: feature_uid.into(),
        planning_item_uid: Some("00000000-0000-4000-8000-000000000002".into()),
        task_spec_sha256: Some("a".repeat(64)),
        parent_task_uid: None,
        subtask_uids: Vec::new(),
        dependency_task_uids: Vec::new(),
        approved_requirement_ids: Vec::new(),
        phase: TaskPhase::Repairing,
        revision: 2,
        approved_plan_sha256: "b".repeat(64),
        implementation_sha256: Some("c".repeat(64)),
        reviewed_code_head_sha: Some("e".repeat(40)),
        reviewed_code_subject_sha256: Some("a".repeat(64)),
        code_review: Some(GateReceipt {
            receipt_uid: "00000000-0000-4000-8000-000000000007".into(),
            subject_uid: task_uid.into(),
            subject_sha256: "c".repeat(64),
            actor: GateActor::IndependentReviewer,
            decision: GateDecision::ChangesRequested,
            recorded_at_unix_ms: 100,
            evidence_refs: Vec::new(),
            prompt_sha256: None,
            prompt_manifest: None,
            reviewer_run_id: Some("00000000-0000-4000-8000-000000000004".into()),
            author_run_id: Some("00000000-0000-4000-8000-000000000003".into()),
            reviewer_session_id: Some("00000000-0000-4000-8000-000000000006".into()),
            author_session_id: Some("00000000-0000-4000-8000-000000000005".into()),
        }),
        review_history: Vec::new(),
        repair_attempts: 0,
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
