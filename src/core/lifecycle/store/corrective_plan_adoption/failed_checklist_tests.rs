use super::*;
use crate::core::{
    lifecycle::{GateActor, TaskPhase},
    planning_work::{
        TaskDecisionAuthorityReceiptV1, TaskDecisionSourceV1, TaskDecisionStatusV1, Work,
    },
};

#[path = "failed_checklist_tests/current_review.rs"]
pub(super) mod current_review;
#[path = "failed_checklist_tests/disposition.rs"]
mod disposition;

#[test]
fn failed_checklist_rejects_unknown_prior_item_origin() {
    let plan = CorrectivePlanV1 {
        decision_uid: id(),
        source_message_id: "synthetic-message".into(),
        source_context_sha256: "a".repeat(64),
        direction_sha256: "b".repeat(64),
        task_spec_sha256: "c".repeat(64),
        approved_plan_sha256: "d".repeat(64),
        rejected_head_sha: "1".repeat(40),
        rejected_diff_sha256: "e".repeat(64),
        rejected_subject_sha256: "f".repeat(64),
        rejected_receipt_uid: id(),
        blocking_finding_ids: vec!["synthetic-finding".into()],
        prior_review_bindings: Vec::new(),
        prior_grant: ConsolidatedRepairAuthorizationV1 {
            task_uid: id(),
            approved_plan_sha256: "d".repeat(64),
            source_message_id: "synthetic-prior-message".into(),
            source_context_sha256: "a".repeat(64),
            direction_decision_uid: id(),
            direction_revision: 1,
            direction_created_at_unix_ms: 1,
            direction_sha256: "b".repeat(64),
            review_receipt_uid: id(),
            review_subject_sha256: "f".repeat(64),
            review_diff_sha256: "e".repeat(64),
            reviewed_head_sha: "2".repeat(40),
            blocking_finding_ids: vec!["synthetic-finding".into()],
            authorized_at_revision: 1,
            consumed: true,
            prior_review_bindings: Vec::new(),
            corrective_plan: None,
        },
        items: vec![
            crate::core::lifecycle::CorrectivePlanItemV1 {
                item_uid: id(),
                instruction: "Synthetic first item".into(),
            },
            crate::core::lifecycle::CorrectivePlanItemV1 {
                item_uid: id(),
                instruction: "Synthetic second item".into(),
            },
        ],
        failed_checklist: None,
    };
    let error = evidence::evidence_pairs(&[("synthetic-finding".into(), id())], &plan).unwrap_err();
    assert!(error.to_string().contains("unknown checklist item"));
}

#[test]
fn failed_checklist_rejects_direction_from_stale_task_intent_revision() {
    use sha2::Digest as _;

    let task_uid = id();
    let feature_uid = id();
    let root_uid = id();
    let cycle_uid = id();
    let source_message_id = "synthetic-revised-message".to_owned();
    let text = "Synthetic revised direction".to_owned();
    let context_sha = "a".repeat(64);
    let task = TaskRecord {
        schema_version: 1,
        task_uid: task_uid.clone(),
        feature_uid: feature_uid.clone(),
        planning_item_uid: Some(id()),
        task_spec_sha256: Some("b".repeat(64)),
        parent_task_uid: None,
        subtask_uids: Vec::new(),
        dependency_task_uids: Vec::new(),
        approved_requirement_ids: Vec::new(),
        phase: TaskPhase::Repairing,
        revision: 1,
        approved_plan_sha256: "c".repeat(64),
        implementation_sha256: None,
        reviewed_code_head_sha: None,
        reviewed_code_subject_sha256: None,
        code_review: None,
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
    };
    let mut root = Work::new(
        format!("task:{root_uid}"),
        "Synthetic root".into(),
        "Synthetic goal".into(),
        "Synthetic detail".into(),
    );
    root.uid = root_uid.clone();
    root.record_revision = 7;
    root.task_intent_cycle_uid = Some(cycle_uid.clone());
    let direction_sha = format!("{:x}", sha2::Sha256::digest(text.as_bytes()));
    let direction = TaskDecisionRecordV1 {
        schema_version: 1,
        decision_uid: id(),
        task_uid: task_uid.clone(),
        task_intent_uid: root_uid.clone(),
        task_intent_cycle_uid: Some(cycle_uid),
        feature_uid,
        task_spec_sha256: "b".repeat(64),
        approved_plan_sha256: "c".repeat(64),
        source_message_id: source_message_id.clone(),
        source_context_sha256: context_sha.clone(),
        source: TaskDecisionSourceV1::ExplicitImplementationDirection,
        authority: GateActor::User,
        authorization_receipt: TaskDecisionAuthorityReceiptV1 {
            schema_version: 1,
            receipt_uid: id(),
            task_uid,
            task_intent_uid: root_uid,
            feature_uid: task.feature_uid.clone(),
            task_spec_sha256: "b".repeat(64),
            approved_plan_sha256: "c".repeat(64),
            source_context_sha256: context_sha,
            source_message_id,
            subject_sha256: direction_sha,
            recorded_at_unix_ms: 10,
        },
        affected_requirement_ids: Vec::new(),
        created_at_unix_ms: 10,
        created_revision: 7,
        status: TaskDecisionStatusV1::Active,
        text,
    };
    let authorization = ConsolidatedRepairAuthorizationV1 {
        task_uid: direction.task_uid.clone(),
        approved_plan_sha256: direction.approved_plan_sha256.clone(),
        source_message_id: direction.source_message_id.clone(),
        source_context_sha256: direction.source_context_sha256.clone(),
        direction_decision_uid: direction.decision_uid.clone(),
        direction_revision: direction.created_revision,
        direction_created_at_unix_ms: direction.created_at_unix_ms,
        direction_sha256: direction.authorization_receipt.subject_sha256.clone(),
        review_receipt_uid: id(),
        review_subject_sha256: "d".repeat(64),
        review_diff_sha256: "e".repeat(64),
        reviewed_head_sha: "3".repeat(40),
        blocking_finding_ids: vec!["synthetic-finding".into()],
        authorized_at_revision: 1,
        consumed: false,
        prior_review_bindings: Vec::new(),
        corrective_plan: None,
    };
    let error =
        validate_new_decision(&direction, &task, &root, &direction, &authorization).unwrap_err();
    assert!(error.to_string().contains("TaskIntent"));
}

#[test]
fn failed_checklist_direction_preserves_required_test_marker_bytes() {
    let decision_uid = id();
    let exact = "repair-checklist item-1 Preserve the review gate require-new-rust-tests item-2 Verify the revised behavior";
    let parsed =
        crate::core::lifecycle::CorrectivePlanItemV1::parse_direction(&decision_uid, exact)
            .unwrap();
    assert!(
        parsed[0]
            .instruction
            .split_ascii_whitespace()
            .any(|token| token == "require-new-rust-tests")
    );

    let removed = exact.replace(" require-new-rust-tests", "");
    assert_ne!(exact, removed);
    let parsed_without_marker =
        crate::core::lifecycle::CorrectivePlanItemV1::parse_direction(&decision_uid, &removed)
            .unwrap();
    assert_ne!(parsed, parsed_without_marker);
}

fn id() -> String {
    uuid::Uuid::new_v4().hyphenated().to_string()
}
