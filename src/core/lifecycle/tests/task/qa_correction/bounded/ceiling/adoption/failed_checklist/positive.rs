use super::super::{TaskDecisionRecordV1, TaskRecord};
use crate::core::lifecycle::{
    ConsolidatedRepairAuthorizationV1, CorrectivePlanAnchorV1, CorrectivePlanV1, GateDecision,
    QaExecutionStatusV1, TaskEvent, TaskPhase, plan_items_sha256,
};

#[path = "positive/proof_specific.rs"]
mod proof_specific;

pub(super) fn adoption_keeps_qa_history_gate(
    bounded: &TaskRecord,
    plan: CorrectivePlanV1,
    failed_pairs: Vec<crate::core::lifecycle::FailedChecklistFindingBindingV1>,
    prior_direction: &TaskDecisionRecordV1,
) {
    let current_grant = bounded.consolidated_repair.as_ref().unwrap();
    let review = bounded.code_review.as_ref().unwrap();
    let failed = plan.failed_checklist.as_ref().unwrap();
    let failed_review_receipt_sha256 = failed.review_receipt_sha256.clone();
    let created_at = review
        .recorded_at_unix_ms
        .max(current_grant.direction_created_at_unix_ms)
        + 1;
    let direction_revision = current_grant.direction_revision + 1;
    let direction_sha256 = sha256(failed.revised_direction_text.as_bytes());
    let mut direction = prior_direction.clone();
    direction.decision_uid = failed.revised_decision_uid.clone();
    direction.source_message_id = plan.source_message_id.clone();
    direction.source_context_sha256 = plan.source_context_sha256.clone();
    direction.text = failed.revised_direction_text.clone();
    direction.created_revision = direction_revision;
    direction.created_at_unix_ms = created_at;
    direction.authorization_receipt.receipt_uid = uuid::Uuid::new_v4().to_string();
    direction.authorization_receipt.source_message_id = plan.source_message_id.clone();
    direction.authorization_receipt.source_context_sha256 = plan.source_context_sha256.clone();
    direction.authorization_receipt.subject_sha256 = direction_sha256.clone();
    direction.authorization_receipt.recorded_at_unix_ms = created_at;

    let prior_grant_sha256 = sha256(&serde_json::to_vec(current_grant).unwrap());
    let review_history_sha256 = sha256(&serde_json::to_vec(&bounded.review_history).unwrap());
    let anchor = CorrectivePlanAnchorV1 {
        task_spec_sha256: plan.task_spec_sha256.clone(),
        prior_grant_decision_uid: current_grant.direction_decision_uid.clone(),
        prior_grant_sha256,
        review_history_sha256,
        review_history_revision: bounded.revision,
        plan_items_sha256: plan_items_sha256(&plan.items, plan.failed_checklist.as_deref())
            .unwrap(),
    };
    let authorization = ConsolidatedRepairAuthorizationV1 {
        task_uid: bounded.task_uid.clone(),
        approved_plan_sha256: bounded.approved_plan_sha256.clone(),
        source_message_id: plan.source_message_id.clone(),
        source_context_sha256: plan.source_context_sha256.clone(),
        direction_decision_uid: direction.decision_uid.clone(),
        direction_revision,
        direction_created_at_unix_ms: created_at,
        direction_sha256,
        review_receipt_uid: review.receipt_uid.clone(),
        review_subject_sha256: bounded.reviewed_code_subject_sha256.clone().unwrap(),
        review_diff_sha256: bounded.implementation_sha256.clone().unwrap(),
        reviewed_head_sha: bounded.reviewed_code_head_sha.clone().unwrap(),
        blocking_finding_ids: plan.blocking_finding_ids.clone(),
        authorized_at_revision: bounded.revision,
        consumed: false,
        prior_review_bindings: plan.prior_review_bindings.clone(),
        corrective_plan: Some(Box::new(anchor)),
    };

    let mut adopted = bounded.clone();
    adopted
        .adopt_failed_checklist_remediation(
            bounded.revision,
            authorization.clone(),
            plan,
            crate::core::lifecycle::FailedChecklistAdoptionEvidence {
                validated_failed_pairs: &failed_pairs,
                review_receipt_sha256: &failed_review_receipt_sha256,
            },
            prior_direction,
            &direction,
        )
        .unwrap();
    assert!(adopted.validate().is_ok());

    let mut wrong_role_persisted = adopted.clone();
    let role = crate::harness::prompt_catalog::PromptRole::PlanReviewer;
    crate::core::lifecycle::tests::set_prompt_role(
        wrong_role_persisted.code_review.as_mut().unwrap(),
        role,
    );
    let latest = wrong_role_persisted.review_history.last_mut().unwrap();
    crate::core::lifecycle::tests::set_prompt_role(latest, role);
    let review_history_sha256 =
        sha256(&serde_json::to_vec(&wrong_role_persisted.review_history).unwrap());
    wrong_role_persisted
        .consolidated_repair
        .as_mut()
        .unwrap()
        .corrective_plan
        .as_mut()
        .unwrap()
        .review_history_sha256 = review_history_sha256;
    assert!(
        wrong_role_persisted
            .code_review
            .as_ref()
            .unwrap()
            .validate()
            .is_ok()
    );
    assert!(wrong_role_persisted.validate().is_err());

    adopted
        .apply(
            adopted.revision,
            TaskEvent::ConsolidatedRepairDispatchClaimed {
                review_subject_sha256: authorization.review_subject_sha256.clone(),
                reviewed_head_sha: authorization.reviewed_head_sha.clone(),
                blocking_finding_ids: authorization.blocking_finding_ids.clone(),
            },
        )
        .unwrap();
    adopted
        .apply(adopted.revision, TaskEvent::BeginConsolidatedRepair)
        .unwrap();
    assert_eq!(adopted.review_history.len(), 13);
    assert_eq!(adopted.repair_attempts, 12);
    assert!(adopted.code_review.is_none());
    let fresh_diff_sha256 = sha256(b"synthetic post-adoption implementation diff");
    let fresh_review_subject_sha256 = sha256(b"synthetic post-adoption independent review subject");
    let fresh_head_sha = sha256(b"synthetic post-adoption source head");
    assert_ne!(fresh_head_sha, authorization.reviewed_head_sha);
    assert!(
        authorization
            .prior_review_bindings
            .iter()
            .all(|binding| fresh_head_sha != binding.reviewed_head_sha)
    );
    assert!(
        adopted
            .qa_correction_authorization
            .as_ref()
            .is_none_or(|qa| { fresh_head_sha != qa.reviewed_head_sha })
    );
    assert!(
        adopted
            .review_history
            .iter()
            .all(|prior| { prior.subject_sha256 != fresh_diff_sha256 })
    );
    assert_ne!(
        fresh_review_subject_sha256,
        authorization.review_subject_sha256
    );
    assert!(
        authorization
            .prior_review_bindings
            .iter()
            .all(|binding| fresh_review_subject_sha256 != binding.review_subject_sha256)
    );
    assert!(
        adopted
            .qa_correction_authorization
            .as_ref()
            .is_none_or(|qa| { fresh_review_subject_sha256 != qa.review_subject_sha256 })
    );
    adopted
        .apply(
            adopted.revision,
            TaskEvent::ImplementationFinished {
                code_sha256: fresh_diff_sha256.clone(),
            },
        )
        .unwrap();
    let mut changed_head_review = review.clone();
    changed_head_review.receipt_uid = uuid::Uuid::new_v4().to_string();
    changed_head_review.subject_sha256 = fresh_diff_sha256;
    changed_head_review.recorded_at_unix_ms = adopted
        .review_history
        .iter()
        .map(|receipt| receipt.recorded_at_unix_ms)
        .max()
        .unwrap()
        .max(created_at)
        + 1;
    assert!(changed_head_review.recorded_at_unix_ms > created_at);
    changed_head_review.reviewer_run_id = Some(uuid::Uuid::new_v4().to_string());
    changed_head_review.reviewer_session_id = Some(uuid::Uuid::new_v4().to_string());
    assert!(adopted.review_history.iter().all(|prior| {
        prior.reviewer_run_id != changed_head_review.reviewer_run_id
            && prior.reviewer_session_id != changed_head_review.reviewer_session_id
    }));

    let before_replayed_head = adopted.clone();
    let mut replayed_head_review = changed_head_review.clone();
    replayed_head_review.receipt_uid = uuid::Uuid::new_v4().to_string();
    replayed_head_review.reviewer_run_id = Some(uuid::Uuid::new_v4().to_string());
    replayed_head_review.reviewer_session_id = Some(uuid::Uuid::new_v4().to_string());
    assert!(
        adopted
            .apply(
                adopted.revision,
                TaskEvent::CodeReview {
                    receipt: replayed_head_review,
                    reviewed_head_sha: authorization.reviewed_head_sha.clone(),
                    review_subject_sha256: sha256(b"synthetic replayed-head review subject"),
                },
            )
            .is_err()
    );
    assert_eq!(adopted, before_replayed_head);

    let mut approved_path = adopted.clone();
    let mut approved_review = changed_head_review.clone();
    approved_review.receipt_uid = uuid::Uuid::new_v4().to_string();
    approved_review.decision = GateDecision::Approved;
    approved_path
        .apply(
            approved_path.revision,
            TaskEvent::CodeReview {
                receipt: approved_review.clone(),
                reviewed_head_sha: fresh_head_sha.clone(),
                review_subject_sha256: sha256(b"synthetic approved review subject"),
            },
        )
        .unwrap();
    assert_eq!(approved_path.phase, TaskPhase::AwaitingRuntimeQa);
    assert_eq!(
        approved_path.qa_execution.as_ref().unwrap().status,
        QaExecutionStatusV1::Pending
    );
    let approved_state = approved_path.clone();
    let mut repeated_approval = approved_review;
    repeated_approval.receipt_uid = uuid::Uuid::new_v4().to_string();
    repeated_approval.reviewer_run_id = Some(uuid::Uuid::new_v4().to_string());
    repeated_approval.reviewer_session_id = Some(uuid::Uuid::new_v4().to_string());
    repeated_approval.recorded_at_unix_ms += 1;
    assert!(approved_path.review_history.iter().all(|prior| {
        prior.reviewer_run_id != repeated_approval.reviewer_run_id
            && prior.reviewer_session_id != repeated_approval.reviewer_session_id
    }));
    assert!(
        approved_path
            .apply(
                approved_path.revision,
                TaskEvent::CodeReview {
                    receipt: repeated_approval,
                    reviewed_head_sha: fresh_head_sha.clone(),
                    review_subject_sha256: sha256(b"synthetic repeated approval subject"),
                },
            )
            .is_err()
    );
    assert_eq!(approved_path, approved_state);

    adopted
        .apply(
            adopted.revision,
            TaskEvent::CodeReview {
                receipt: changed_head_review.clone(),
                reviewed_head_sha: fresh_head_sha.clone(),
                review_subject_sha256: fresh_review_subject_sha256,
            },
        )
        .unwrap();
    assert_eq!(adopted.review_history.len(), 14);
    assert_eq!(adopted.repair_attempts, 12);
    assert!(adopted.validate().is_ok());
    assert_eq!(
        adopted.code_review.as_ref().unwrap().decision,
        GateDecision::ChangesRequested
    );
    assert_eq!(adopted.phase, TaskPhase::Repairing);
    let rejected_state = adopted.clone();
    assert!(
        adopted
            .apply(
                adopted.revision,
                TaskEvent::CodeReview {
                    receipt: changed_head_review,
                    reviewed_head_sha: fresh_head_sha,
                    review_subject_sha256: sha256(b"synthetic repeated rejection subject"),
                },
            )
            .is_err()
    );
    assert_eq!(adopted, rejected_state);
    proof_specific::exercise(&mut adopted, &direction);
}

fn sha256(bytes: &[u8]) -> String {
    use sha2::Digest as _;
    format!("{:x}", sha2::Sha256::digest(bytes))
}
