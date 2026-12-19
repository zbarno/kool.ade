use crate::core::{
    lifecycle::{
        ConsolidatedRepairAuthorizationV1, ConsolidatedRepairReviewBindingV1,
        CorrectivePlanAnchorV1, CorrectivePlanItemV1, FailedChecklistFindingBindingV1,
        FailedChecklistRemediationV1, TaskEvent,
    },
    planning_work::TaskDecisionStatusV1,
};

#[path = "proof_specific/changed_failed_set.rs"]
mod changed_failed_set;
#[path = "proof_specific/historical_timestamps.rs"]
mod historical_timestamps;
#[path = "proof_specific/mismatches.rs"]
mod mismatches;
#[path = "proof_specific/rejections.rs"]
mod rejections;

use super::super::{TaskDecisionRecordV1, TaskRecord};

pub(super) fn exercise(task: &mut TaskRecord, prior_direction: &TaskDecisionRecordV1) {
    let current = task.corrective_plan.as_ref().unwrap().clone();
    assert!(current.failed_checklist.is_some());

    let mut rejected_review = task.code_review.as_ref().unwrap().clone();
    rejected_review.evidence_refs.extend([
        "review-checklist-evidence:v1".into(),
        "checklist-test-bindings-v1".into(),
        format!("review-receipt-sha256:{}", "c".repeat(64)),
    ]);
    *task.code_review.as_mut().unwrap() = rejected_review.clone();
    *task.review_history.last_mut().unwrap() = rejected_review.clone();

    let revised_decision_uid = uuid::Uuid::new_v4().hyphenated().to_string();
    let revised_direction_text = CorrectivePlanItemV1::direction_text(&[
        "require-new-rust-tests Replace the prior alias-based instruction with direct source and test obligations require-source-change=src/example.rs require-new-rust-test=proof_path_rejects_alias require-test-calls=check_one,check_two".into(),
        current.items[1].instruction.clone(),
    ])
    .unwrap();
    let failed_pairs = vec![FailedChecklistFindingBindingV1 {
        finding_id: "synthetic-alias-finding".into(),
        prior_item_index: 0,
        prior_item_uid: current.items[0].item_uid.clone(),
    }];
    let failed = FailedChecklistRemediationV1 {
        prior_plan: Box::new(current.clone()),
        prior_decision_uid: current.decision_uid.clone(),
        rejected_receipt_uid: rejected_review.receipt_uid.clone(),
        rejected_head_sha: task.reviewed_code_head_sha.clone().unwrap(),
        rejected_diff_sha256: task.implementation_sha256.clone().unwrap(),
        rejected_subject_sha256: task.reviewed_code_subject_sha256.clone().unwrap(),
        blocking_finding_ids: vec!["synthetic-alias-finding".into()],
        review_receipt_sha256: "c".repeat(64),
        revised_decision_uid: revised_decision_uid.clone(),
        revised_direction_text: revised_direction_text.clone(),
        prior_item_uids: current
            .items
            .iter()
            .map(|item| item.item_uid.clone())
            .collect(),
        failed_item_indexes: vec![0],
        bindings: failed_pairs.clone(),
    };
    let mut proposal = current.clone();
    proposal.decision_uid = revised_decision_uid.clone();
    proposal.source_message_id = "synthetic-proof-direction".into();
    proposal.source_context_sha256 = "a".repeat(64);
    proposal.direction_sha256 = sha256(revised_direction_text.as_bytes());
    proposal.rejected_receipt_uid = failed.rejected_receipt_uid.clone();
    proposal.rejected_head_sha = failed.rejected_head_sha.clone();
    proposal.rejected_diff_sha256 = failed.rejected_diff_sha256.clone();
    proposal.rejected_subject_sha256 = failed.rejected_subject_sha256.clone();
    proposal.blocking_finding_ids = failed.blocking_finding_ids.clone();
    proposal.items =
        CorrectivePlanItemV1::parse_direction(&revised_decision_uid, &revised_direction_text)
            .unwrap();
    let grant = task.consolidated_repair.as_ref().unwrap().clone();
    proposal.prior_review_bindings = grant.prior_review_bindings.clone();
    proposal
        .prior_review_bindings
        .push(ConsolidatedRepairReviewBindingV1 {
            review_receipt_uid: grant.review_receipt_uid.clone(),
            review_subject_sha256: grant.review_subject_sha256.clone(),
            review_diff_sha256: grant.review_diff_sha256.clone(),
            reviewed_head_sha: grant.reviewed_head_sha.clone(),
        });
    assert_eq!(proposal.prior_review_bindings.len(), 9);
    proposal.prior_grant = grant.clone();
    proposal.failed_checklist = Some(Box::new(failed));
    historical_timestamps::exercise(task, &proposal);

    let mut tied_timestamp = task.clone();
    let grant_timestamp = grant.direction_created_at_unix_ms;
    tied_timestamp
        .code_review
        .as_mut()
        .unwrap()
        .recorded_at_unix_ms = grant_timestamp;
    tied_timestamp
        .review_history
        .last_mut()
        .unwrap()
        .recorded_at_unix_ms = grant_timestamp;
    assert!(!tied_timestamp.can_propose_failed_checklist_remediation(
        &proposal,
        &failed_pairs,
        prior_direction,
    ));

    let mut missing_calls = proposal.clone();
    let remediation = missing_calls.failed_checklist.as_mut().unwrap();
    remediation.revised_direction_text = CorrectivePlanItemV1::direction_text(&[
        "require-new-rust-tests Replace the instruction require-source-change=src/example.rs require-new-rust-test=proof_path_rejects_alias".into(),
        current.items[1].instruction.clone(),
    ])
    .unwrap();
    missing_calls.direction_sha256 = sha256(remediation.revised_direction_text.as_bytes());
    missing_calls.items = CorrectivePlanItemV1::parse_direction(
        &remediation.revised_decision_uid,
        &remediation.revised_direction_text,
    )
    .unwrap();
    assert!(!task.can_propose_failed_checklist_remediation(
        &missing_calls,
        &failed_pairs,
        prior_direction,
    ));
    rejections::exercise(task, &proposal, &current, &failed_pairs, prior_direction);
    let mut changed_passed_item = proposal.clone();
    let remediation = changed_passed_item.failed_checklist.as_mut().unwrap();
    remediation.revised_direction_text = CorrectivePlanItemV1::direction_text(&[
        "require-new-rust-tests Replace the prior alias-based instruction require-source-change=src/example.rs require-new-rust-test=proof_path_rejects_alias require-test-calls=check_one,check_two".into(),
        format!("{} altered", current.items[1].instruction),
    ])
    .unwrap();
    changed_passed_item.direction_sha256 = sha256(remediation.revised_direction_text.as_bytes());
    changed_passed_item.items = CorrectivePlanItemV1::parse_direction(
        &remediation.revised_decision_uid,
        &remediation.revised_direction_text,
    )
    .unwrap();
    assert!(!task.can_propose_failed_checklist_remediation(
        &changed_passed_item,
        &failed_pairs,
        prior_direction,
    ));
    let mut recursive = proposal.clone();
    recursive
        .failed_checklist
        .as_mut()
        .unwrap()
        .prior_plan
        .failed_checklist
        .as_mut()
        .unwrap()
        .prior_plan
        .failed_checklist = current.failed_checklist.clone();
    assert!(!task.can_propose_failed_checklist_remediation(
        &recursive,
        &failed_pairs,
        prior_direction,
    ));
    assert!(task.can_propose_failed_checklist_remediation(
        &proposal,
        &failed_pairs,
        prior_direction,
    ));

    changed_failed_set::exercise(task, &proposal, &current, &failed_pairs, prior_direction);

    let mut direction = prior_direction.clone();
    direction.decision_uid = revised_decision_uid;
    direction.source_message_id = proposal.source_message_id.clone();
    direction.source_context_sha256 = proposal.source_context_sha256.clone();
    direction.text = revised_direction_text;
    direction.created_revision = grant.direction_revision + 1;
    direction.created_at_unix_ms = rejected_review.recorded_at_unix_ms + 1;
    direction.authorization_receipt.receipt_uid = uuid::Uuid::new_v4().to_string();
    direction.authorization_receipt.source_message_id = direction.source_message_id.clone();
    direction.authorization_receipt.source_context_sha256 = direction.source_context_sha256.clone();
    direction.authorization_receipt.subject_sha256 = proposal.direction_sha256.clone();
    direction.authorization_receipt.recorded_at_unix_ms = direction.created_at_unix_ms;
    direction.status = TaskDecisionStatusV1::Active;

    let anchor = CorrectivePlanAnchorV1 {
        task_spec_sha256: proposal.task_spec_sha256.clone(),
        prior_grant_decision_uid: grant.direction_decision_uid.clone(),
        prior_grant_sha256: sha256(&serde_json::to_vec(&grant).unwrap()),
        review_history_sha256: sha256(&serde_json::to_vec(&task.review_history).unwrap()),
        review_history_revision: task.revision,
        plan_items_sha256: crate::core::lifecycle::plan_items_sha256(
            &proposal.items,
            proposal.failed_checklist.as_deref(),
        )
        .unwrap(),
    };
    let authorization = ConsolidatedRepairAuthorizationV1 {
        task_uid: task.task_uid.clone(),
        approved_plan_sha256: task.approved_plan_sha256.clone(),
        source_message_id: proposal.source_message_id.clone(),
        source_context_sha256: proposal.source_context_sha256.clone(),
        direction_decision_uid: proposal.decision_uid.clone(),
        direction_revision: direction.created_revision,
        direction_created_at_unix_ms: direction.created_at_unix_ms,
        direction_sha256: proposal.direction_sha256.clone(),
        review_receipt_uid: rejected_review.receipt_uid.clone(),
        review_subject_sha256: task.reviewed_code_subject_sha256.clone().unwrap(),
        review_diff_sha256: task.implementation_sha256.clone().unwrap(),
        reviewed_head_sha: task.reviewed_code_head_sha.clone().unwrap(),
        blocking_finding_ids: proposal.blocking_finding_ids.clone(),
        authorized_at_revision: task.revision,
        consumed: false,
        prior_review_bindings: proposal.prior_review_bindings.clone(),
        corrective_plan: Some(Box::new(anchor)),
    };
    task.adopt_failed_checklist_remediation(
        task.revision,
        authorization.clone(),
        proposal,
        crate::core::lifecycle::FailedChecklistAdoptionEvidence {
            validated_failed_pairs: &failed_pairs,
            review_receipt_sha256: &"c".repeat(64),
        },
        prior_direction,
        &direction,
    )
    .unwrap();
    mismatches::rejects_rehashed_nested_mismatches(task);
    task.apply(
        task.revision,
        TaskEvent::ConsolidatedRepairDispatchClaimed {
            review_subject_sha256: authorization.review_subject_sha256.clone(),
            reviewed_head_sha: authorization.reviewed_head_sha.clone(),
            blocking_finding_ids: authorization.blocking_finding_ids.clone(),
        },
    )
    .unwrap();
    task.apply(task.revision, TaskEvent::BeginConsolidatedRepair)
        .unwrap();
    assert_eq!(task.review_history.len(), 14);
    assert_eq!(task.repair_attempts, 13);
    task.apply(
        task.revision,
        TaskEvent::ImplementationFinished {
            code_sha256: sha256(b"synthetic proof-specific implementation"),
        },
    )
    .unwrap();
    let mut final_review = rejected_review;
    final_review.receipt_uid = uuid::Uuid::new_v4().to_string();
    final_review.subject_sha256 = task.implementation_sha256.clone().unwrap();
    final_review.recorded_at_unix_ms += 10;
    final_review.reviewer_run_id = Some(uuid::Uuid::new_v4().to_string());
    final_review.reviewer_session_id = Some(uuid::Uuid::new_v4().to_string());
    assert!(
        task.apply(
            task.revision,
            TaskEvent::CodeReview {
                receipt: final_review,
                reviewed_head_sha: "3".repeat(40),
                review_subject_sha256: sha256(b"synthetic proof-specific review subject"),
            },
        )
        .is_ok()
    );
    assert!(!task.can_begin_consolidated_repair());
    assert!(!task.can_receive_consolidated_repair_approval());
    assert_eq!(task.review_history.len(), task.max_review_history());
    assert!(task.validate().is_ok());
}

fn sha256(bytes: &[u8]) -> String {
    use sha2::Digest as _;
    format!("{:x}", sha2::Sha256::digest(bytes))
}
