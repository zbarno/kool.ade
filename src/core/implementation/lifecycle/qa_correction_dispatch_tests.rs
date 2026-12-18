use super::*;
use sha2::Digest as _;

fn authorization() -> crate::core::lifecycle::QaCorrectionAuthorizationV1 {
    crate::core::lifecycle::QaCorrectionAuthorizationV1 {
        task_uid: "00000000-0000-4000-8000-000000000099".into(),
        approved_plan_sha256: "b".repeat(64),
        qa_run_id: "00000000-0000-4000-8000-000000000006".into(),
        report_sha256: "1".repeat(64),
        evidence_manifest_sha256: "2".repeat(64),
        review_receipt_uid: "00000000-0000-4000-8000-000000000007".into(),
        review_subject_sha256: "3".repeat(64),
        reviewed_head_sha: "4".repeat(40),
        reviewed_diff_sha256: "5".repeat(64),
        operator_decision_uid: "00000000-0000-4000-8000-000000000003".into(),
        operator_message_id: "message-1".into(),
        operator_created_at_unix_ms: 101,
        operator_source_context_sha256: "c".repeat(64),
        direction_sha256: format!("{:x}", sha2::Sha256::digest(b"direction")),
        authorized_at_revision: 7,
    }
}

fn direction() -> crate::core::planning_work::TaskDecisionRecordV1 {
    use crate::core::planning_work::{
        TaskDecisionAuthorityReceiptV1, TaskDecisionRecordV1, TaskDecisionSourceV1,
        TaskDecisionStatusV1,
    };
    let text = "direction";
    let source_context_sha256 = "c".repeat(64);
    TaskDecisionRecordV1 {
        schema_version: 1,
        decision_uid: "00000000-0000-4000-8000-000000000003".into(),
        task_uid: "00000000-0000-4000-8000-000000000099".into(),
        task_intent_uid: "00000000-0000-4000-8000-000000000001".into(),
        task_intent_cycle_uid: None,
        feature_uid: "00000000-0000-4000-8000-000000000004".into(),
        task_spec_sha256: "a".repeat(64),
        approved_plan_sha256: "b".repeat(64),
        source_message_id: "message-1".into(),
        source_context_sha256: source_context_sha256.clone(),
        source: TaskDecisionSourceV1::ExplicitImplementationDirection,
        authority: crate::core::lifecycle::GateActor::User,
        authorization_receipt: TaskDecisionAuthorityReceiptV1 {
            schema_version: 1,
            receipt_uid: "00000000-0000-4000-8000-000000000005".into(),
            task_uid: "00000000-0000-4000-8000-000000000099".into(),
            task_intent_uid: "00000000-0000-4000-8000-000000000001".into(),
            feature_uid: "00000000-0000-4000-8000-000000000004".into(),
            task_spec_sha256: "a".repeat(64),
            approved_plan_sha256: "b".repeat(64),
            source_context_sha256,
            source_message_id: "message-1".into(),
            subject_sha256: format!("{:x}", sha2::Sha256::digest(text.as_bytes())),
            recorded_at_unix_ms: 101,
        },
        affected_requirement_ids: Vec::new(),
        created_at_unix_ms: 101,
        created_revision: 1,
        status: TaskDecisionStatusV1::Active,
        text: text.into(),
    }
}

#[test]
fn qa_correction_requires_the_exact_current_operator_direction() {
    let authorization = authorization();
    let task_uid = authorization.task_uid.as_str();
    let plan = authorization.approved_plan_sha256.as_str();
    let direction = direction();
    assert!(current_direction_matches(
        &authorization,
        task_uid,
        plan,
        &authorization.operator_decision_uid,
        &direction,
    ));

    let mut stale_message = authorization.clone();
    stale_message.operator_message_id = "message-old".into();
    assert!(!current_direction_matches(
        &stale_message,
        task_uid,
        plan,
        &authorization.operator_decision_uid,
        &direction,
    ));
    assert!(!current_direction_matches(
        &authorization,
        task_uid,
        plan,
        "00000000-0000-4000-8000-000000000008",
        &direction,
    ));

    let mut changed_timestamp = direction.clone();
    changed_timestamp.created_at_unix_ms += 1;
    assert!(!current_direction_matches(
        &authorization,
        task_uid,
        plan,
        &authorization.operator_decision_uid,
        &changed_timestamp,
    ));

    let mut changed_context = direction.clone();
    changed_context.source_context_sha256 = "d".repeat(64);
    assert!(!current_direction_matches(
        &authorization,
        task_uid,
        plan,
        &authorization.operator_decision_uid,
        &changed_context,
    ));

    let mut revoked = direction;
    revoked.status = crate::core::planning_work::TaskDecisionStatusV1::Revoked;
    assert!(!current_direction_matches(
        &authorization,
        task_uid,
        plan,
        &authorization.operator_decision_uid,
        &revoked,
    ));
}

#[test]
fn lifecycle_task_planning_item_and_task_intent_root_are_distinct_identities() {
    let lifecycle_task_uid = "lifecycle-task-uuid";
    let planning_item_uid = "implementation-work-item-uuid";
    let task_intent_root_uid = "task-intent-root-uuid";

    assert!(planning_identity_matches(
        Some(planning_item_uid),
        Some(planning_item_uid)
    ));
    assert_ne!(lifecycle_task_uid, planning_item_uid);
    assert_ne!(task_intent_root_uid, planning_item_uid);
    assert_ne!(lifecycle_task_uid, task_intent_root_uid);
    assert!(!planning_identity_matches(
        Some(planning_item_uid),
        Some(lifecycle_task_uid)
    ));
    assert!(!planning_identity_matches(
        Some(planning_item_uid),
        Some(task_intent_root_uid)
    ));
}

#[test]
fn persisted_lifecycle_phase_selects_author_or_reviewer_recovery() {
    use crate::core::lifecycle::TaskPhase;
    use ImplementationStatus as Status;

    assert_eq!(
        stage_for(TaskPhase::Running, true, Status::AwaitingApproval),
        Some(QaCorrectionStage::Author)
    );
    assert_eq!(
        stage_for(TaskPhase::ReReview, true, Status::ReadyToPublish),
        Some(QaCorrectionStage::ReviewerRecovery)
    );
    assert_eq!(
        stage_for(TaskPhase::AwaitingReview, true, Status::Blocked),
        Some(QaCorrectionStage::ReviewerRecovery)
    );
    for phase in [
        TaskPhase::AwaitingRuntimeQa,
        TaskPhase::AwaitingSpecReconciliation,
        TaskPhase::Done,
    ] {
        assert_eq!(stage_for(phase, true, Status::Preparing), None);
    }
    assert_eq!(
        stage_for(TaskPhase::Running, false, Status::Preparing),
        None
    );
}

#[test]
fn preparing_blocked_and_interrupted_keep_the_persisted_author_correction_stage() {
    use crate::core::lifecycle::TaskPhase;
    use ImplementationStatus as Status;

    for status in [Status::Preparing, Status::Blocked, Status::Interrupted] {
        assert_eq!(
            stage_for(TaskPhase::Running, true, status),
            Some(QaCorrectionStage::Author)
        );
    }
}

#[test]
fn reviewer_recovery_requires_changed_verified_candidate_and_no_prior_review_gate() {
    let old_head = "4".repeat(40);
    let new_head = "5".repeat(40);
    let old_diff = "a".repeat(64);
    let new_diff = "b".repeat(64);
    let binding = |verified_head, actual_head, has_review| VerifiedReviewBinding {
        authorized_head: &old_head,
        authorized_diff: &old_diff,
        task_diff: Some(&new_diff),
        reviewed_head: None,
        reviewed_subject: None,
        has_review,
        verified_head,
        actual_head,
    };
    assert!(verified_review_binding_matches(binding(
        Some(&new_head),
        &new_head,
        false
    )));
    assert!(!verified_review_binding_matches(binding(
        Some(&old_head),
        &old_head,
        false
    )));
    assert!(!verified_review_binding_matches(binding(
        Some(&new_head),
        &old_head,
        false
    )));
    assert!(!verified_review_binding_matches(binding(
        Some(&new_head),
        &new_head,
        true
    )));
}

#[test]
fn interrupted_verified_handoff_requires_changed_head_and_diff() {
    let prior_head = "4".repeat(40);
    let prior_diff = "a".repeat(64);
    let next_head = "5".repeat(40);
    let next_diff = "b".repeat(64);

    assert!(super::verified_handoff::verified_handoff_is_changed(
        &prior_head,
        &prior_diff,
        &next_head,
        &next_diff
    ));
    assert!(!super::verified_handoff::verified_handoff_is_changed(
        &prior_head,
        &prior_diff,
        &prior_head,
        &next_diff
    ));
    assert!(!super::verified_handoff::verified_handoff_is_changed(
        &prior_head,
        &prior_diff,
        &next_head,
        &prior_diff
    ));
}
