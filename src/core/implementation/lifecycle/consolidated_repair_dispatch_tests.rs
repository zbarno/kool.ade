use super::{
    authorization_matches_current_direction, claimed_batch_work_status, planning_identity_matches,
    recovered_review_state_matches,
};

fn interrupted_corrective_task(
    phase: crate::core::lifecycle::TaskPhase,
) -> (
    crate::core::lifecycle::TaskRecord,
    crate::core::lifecycle::ConsolidatedRepairAuthorizationV1,
) {
    use crate::core::lifecycle::{GateActor, GateDecision, GateReceipt, TaskRecord};
    let task_uid = "00000000-0000-4000-8000-000000000041";
    let receipt = GateReceipt {
        receipt_uid: "00000000-0000-4000-8000-000000000042".into(),
        subject_uid: task_uid.into(),
        subject_sha256: "a".repeat(64),
        actor: GateActor::IndependentReviewer,
        decision: GateDecision::ChangesRequested,
        recorded_at_unix_ms: 10,
        evidence_refs: vec!["synthetic/rejected-gate".into()],
        prompt_sha256: None,
        prompt_manifest: None,
        reviewer_run_id: Some("00000000-0000-4000-8000-000000000043".into()),
        author_run_id: Some("00000000-0000-4000-8000-000000000044".into()),
        reviewer_session_id: Some("00000000-0000-4000-8000-000000000045".into()),
        author_session_id: Some("00000000-0000-4000-8000-000000000046".into()),
    };
    let authorization = crate::core::lifecycle::ConsolidatedRepairAuthorizationV1 {
        task_uid: task_uid.into(),
        approved_plan_sha256: "b".repeat(64),
        source_message_id: "synthetic/direction".into(),
        source_context_sha256: "c".repeat(64),
        direction_decision_uid: "00000000-0000-4000-8000-000000000047".into(),
        direction_revision: 2,
        direction_created_at_unix_ms: 11,
        direction_sha256: "d".repeat(64),
        review_receipt_uid: receipt.receipt_uid.clone(),
        review_subject_sha256: "e".repeat(64),
        review_diff_sha256: receipt.subject_sha256.clone(),
        reviewed_head_sha: "f".repeat(40),
        blocking_finding_ids: vec!["finding-1".into()],
        authorized_at_revision: 4,
        consumed: true,
        prior_review_bindings: Vec::new(),
        corrective_plan: Some(Box::new(crate::core::lifecycle::CorrectivePlanAnchorV1 {
            task_spec_sha256: "9".repeat(64),
            prior_grant_sha256: "8".repeat(64),
            prior_grant_decision_uid: "00000000-0000-4000-8000-000000000048".into(),
            review_history_sha256: "7".repeat(64),
            review_history_revision: 3,
            plan_items_sha256: "6".repeat(64),
        })),
    };
    let task = TaskRecord {
        schema_version: 1,
        task_uid: task_uid.into(),
        feature_uid: "00000000-0000-4000-8000-000000000049".into(),
        planning_item_uid: Some("00000000-0000-4000-8000-000000000050".into()),
        task_spec_sha256: Some("9".repeat(64)),
        parent_task_uid: None,
        subtask_uids: Vec::new(),
        dependency_task_uids: Vec::new(),
        approved_requirement_ids: vec!["REQ-1".into()],
        phase,
        revision: 5,
        approved_plan_sha256: authorization.approved_plan_sha256.clone(),
        implementation_sha256: Some(authorization.review_diff_sha256.clone()),
        reviewed_code_head_sha: (phase == crate::core::lifecycle::TaskPhase::Repairing)
            .then(|| authorization.reviewed_head_sha.clone()),
        reviewed_code_subject_sha256: (phase == crate::core::lifecycle::TaskPhase::Repairing)
            .then(|| authorization.review_subject_sha256.clone()),
        code_review: (phase == crate::core::lifecycle::TaskPhase::Repairing)
            .then(|| receipt.clone()),
        review_history: vec![receipt],
        repair_attempts: if phase == crate::core::lifecycle::TaskPhase::Running {
            4
        } else {
            3
        },
        consolidated_repair: Some(authorization.clone()),
        corrective_plan: Some(crate::core::lifecycle::CorrectivePlanV1 {
            decision_uid: authorization.direction_decision_uid.clone(),
            source_message_id: authorization.source_message_id.clone(),
            source_context_sha256: authorization.source_context_sha256.clone(),
            direction_sha256: authorization.direction_sha256.clone(),
            task_spec_sha256: "9".repeat(64),
            approved_plan_sha256: authorization.approved_plan_sha256.clone(),
            rejected_head_sha: authorization.reviewed_head_sha.clone(),
            rejected_diff_sha256: authorization.review_diff_sha256.clone(),
            rejected_subject_sha256: authorization.review_subject_sha256.clone(),
            rejected_receipt_uid: authorization.review_receipt_uid.clone(),
            prior_review_bindings: Vec::new(),
            items: vec![crate::core::lifecycle::CorrectivePlanItemV1 {
                item_uid: "00000000-0000-4000-8000-000000000051".into(),
                instruction: "Address rejected finding".into(),
            }],
            blocking_finding_ids: vec!["finding-1".into()],
            prior_grant: authorization.clone(),
            failed_checklist: None,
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
    (task, authorization)
}

#[test]
fn saved_corrective_recovery_accepts_persisted_claim_and_begin_interruption_states() {
    use crate::core::lifecycle::TaskPhase;

    for phase in [TaskPhase::Repairing, TaskPhase::Running] {
        let (task, authorization) = interrupted_corrective_task(phase);
        if phase == TaskPhase::Running {
            assert!(task.code_review.is_none());
            assert!(task.reviewed_code_head_sha.is_none());
            assert!(task.reviewed_code_subject_sha256.is_none());
        }
        assert!(recovered_review_state_matches(&task, &authorization));
    }
}

#[test]
fn saved_corrective_recovery_rejects_reused_or_unrelated_review_grants() {
    use crate::core::lifecycle::TaskPhase;

    let (mut task, authorization) = interrupted_corrective_task(TaskPhase::Running);
    task.review_history.clear();
    assert!(!recovered_review_state_matches(&task, &authorization));
    let (task, mut authorization) = interrupted_corrective_task(TaskPhase::Running);
    authorization.consumed = false;
    assert!(!recovered_review_state_matches(&task, &authorization));
}

#[test]
fn repair_context_uses_planning_item_uid_when_lifecycle_uid_is_distinct() {
    let lifecycle_task_uid = "lifecycle-task-1";
    let planning_item_uid = "planning-item-1";
    assert_ne!(lifecycle_task_uid, planning_item_uid);
    assert!(planning_identity_matches(
        planning_item_uid,
        planning_item_uid,
        Some(planning_item_uid),
    ));
    assert!(!planning_identity_matches(
        planning_item_uid,
        lifecycle_task_uid,
        Some(planning_item_uid),
    ));
}

#[test]
fn direction_owner_uses_decision_intent_uid_not_ticket_uid() {
    let lifecycle_task_uid = uuid::Uuid::new_v4().hyphenated().to_string();
    let planning_ticket_uid = uuid::Uuid::new_v4().hyphenated().to_string();
    let intent_root_uid = uuid::Uuid::new_v4().hyphenated().to_string();
    let feature_uid = uuid::Uuid::new_v4().hyphenated().to_string();
    let decision_uid = uuid::Uuid::new_v4().hyphenated().to_string();
    assert_ne!(lifecycle_task_uid, planning_ticket_uid);
    assert_ne!(planning_ticket_uid, intent_root_uid);
    assert_ne!(lifecycle_task_uid, intent_root_uid);

    let mut root = crate::core::planning_work::Work::new(
        "synthetic-root".into(),
        "Synthetic root".into(),
        "Synthetic request".into(),
        "Synthetic detail".into(),
    );
    root.uid = intent_root_uid.clone();
    root.task_intent_uid = Some(intent_root_uid.clone());
    root.feature_uid = Some(feature_uid.clone());
    let mut decision = crate::core::implementation::repair_checklist::tests::direction("direction");
    decision.decision_uid = decision_uid.clone();
    decision.task_uid = lifecycle_task_uid.clone();
    decision.task_intent_uid = intent_root_uid.clone();
    decision.feature_uid = feature_uid.clone();
    root.task_decisions.push(decision);
    let work = [root];

    let (owner, found) = super::direction::unique_owner_for_decision(
        &work,
        &lifecycle_task_uid,
        &feature_uid,
        &decision_uid,
    )
    .unwrap();
    assert_eq!(owner.uid, intent_root_uid);
    assert_ne!(owner.uid, planning_ticket_uid);
    assert_eq!(found.task_uid, lifecycle_task_uid);
    assert!(
        super::direction::unique_owner_for_decision(
            &work,
            &planning_ticket_uid,
            &feature_uid,
            &decision_uid,
        )
        .is_none()
    );
    assert!(
        super::direction::unique_owner_for_decision(
            &work,
            &lifecycle_task_uid,
            &uuid::Uuid::new_v4().hyphenated().to_string(),
            &decision_uid,
        )
        .is_none()
    );
}

#[test]
fn exhausted_approved_batch_can_retry_needs_attention_without_reclaiming_approval() {
    use crate::core::planning_work::WorkStatus;

    assert!(claimed_batch_work_status(WorkStatus::InProgress));
    assert!(claimed_batch_work_status(WorkStatus::NeedsAttention));
    assert!(!claimed_batch_work_status(WorkStatus::Todo));
    assert!(!claimed_batch_work_status(WorkStatus::Done));
}

#[test]
fn exhausted_repair_requires_policy_and_validated_direction_to_match_persisted_latest() {
    use crate::core::implementation::repair_checklist::tests::direction;

    let uid = "00000000-0000-4000-8000-000000000011";
    let current = direction("latest operator direction");
    assert!(authorization_matches_current_direction(
        uid,
        Some(uid),
        Some(&current),
        &current
    ));
    assert!(!authorization_matches_current_direction(
        uid,
        None,
        Some(&current),
        &current
    ));
    assert!(!authorization_matches_current_direction(
        uid,
        Some("00000000-0000-4000-8000-000000000099"),
        Some(&current),
        &current
    ));
    assert!(!authorization_matches_current_direction(
        uid,
        Some(uid),
        None,
        &current
    ));

    let mut prior_uid = current.clone();
    prior_uid.decision_uid = "00000000-0000-4000-8000-000000000099".into();
    assert!(!authorization_matches_current_direction(
        uid,
        Some(uid),
        Some(&prior_uid),
        &current
    ));

    let stale = direction("older operator direction");
    assert!(!authorization_matches_current_direction(
        uid,
        Some(uid),
        Some(&stale),
        &current
    ));
    let mut revoked = current.clone();
    revoked.status = crate::core::planning_work::TaskDecisionStatusV1::Revoked;
    assert!(!authorization_matches_current_direction(
        uid,
        Some(uid),
        Some(&revoked),
        &revoked
    ));
}
