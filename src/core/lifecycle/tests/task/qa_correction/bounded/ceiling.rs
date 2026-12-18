use super::*;

pub(super) fn assert_repair_attempt_ceiling(mut ceiling_task: TaskRecord) {
    let mut ceiling_review = receipt(
        GateActor::IndependentReviewer,
        GateDecision::ChangesRequested,
        &ceiling_task.task_uid,
    );
    ceiling_review.subject_sha256 = "f".repeat(64);
    ceiling_review.recorded_at_unix_ms = 14;
    ceiling_review.reviewer_run_id = Some(id());
    ceiling_review.reviewer_session_id = Some(id());
    ceiling_task
        .apply(
            ceiling_task.revision,
            TaskEvent::CodeReview {
                receipt: ceiling_review.clone(),
                reviewed_head_sha: "0".repeat(40),
                review_subject_sha256: "6".repeat(64),
            },
        )
        .unwrap();
    let prior = ceiling_task.consolidated_repair.as_ref().unwrap().clone();
    let mut prior_review_bindings = prior.prior_review_bindings.clone();
    prior_review_bindings.push(ConsolidatedRepairReviewBindingV1 {
        review_receipt_uid: prior.review_receipt_uid.clone(),
        review_subject_sha256: prior.review_subject_sha256.clone(),
        review_diff_sha256: prior.review_diff_sha256.clone(),
        reviewed_head_sha: prior.reviewed_head_sha.clone(),
    });
    let ceiling_authorization = ConsolidatedRepairAuthorizationV1 {
        task_uid: ceiling_task.task_uid.clone(),
        approved_plan_sha256: ceiling_task.approved_plan_sha256.clone(),
        source_message_id: id(),
        source_context_sha256: "7".repeat(64),
        direction_decision_uid: id(),
        direction_revision: prior.direction_revision + 1,
        direction_created_at_unix_ms: ceiling_review.recorded_at_unix_ms + 1,
        direction_sha256: "8".repeat(64),
        review_receipt_uid: ceiling_review.receipt_uid.clone(),
        review_subject_sha256: "6".repeat(64),
        review_diff_sha256: ceiling_review.subject_sha256.clone(),
        reviewed_head_sha: "0".repeat(40),
        blocking_finding_ids: vec!["finding-ceiling".into()],
        authorized_at_revision: ceiling_task.revision,
        consumed: false,
        prior_review_bindings,
    };
    ceiling_task
        .apply(
            ceiling_task.revision,
            TaskEvent::ConsolidatedRepairAuthorized {
                authorization: ceiling_authorization.clone(),
            },
        )
        .unwrap();
    claim_and_begin_repair(&mut ceiling_task, &ceiling_authorization);
    ceiling_task
        .apply(
            ceiling_task.revision,
            TaskEvent::ImplementationFinished {
                code_sha256: "9".repeat(64),
            },
        )
        .unwrap();
    let mut ceiling_review_result = receipt(
        GateActor::IndependentReviewer,
        GateDecision::ChangesRequested,
        &ceiling_task.task_uid,
    );
    ceiling_review_result.subject_sha256 = "9".repeat(64);
    ceiling_review_result.recorded_at_unix_ms = 16;
    ceiling_review_result.reviewer_run_id = Some(id());
    ceiling_review_result.reviewer_session_id = Some(id());
    ceiling_task
        .apply(
            ceiling_task.revision,
            TaskEvent::CodeReview {
                receipt: ceiling_review_result,
                reviewed_head_sha: "1".repeat(40),
                review_subject_sha256: "a".repeat(64),
            },
        )
        .unwrap();
    assert_eq!(ceiling_task.repair_attempts, 10);
    assert_eq!(ceiling_task.review_history.len(), 12);
    assert!(!ceiling_task.can_begin_consolidated_repair());
    assert!(!ceiling_task.can_receive_consolidated_repair_approval());
    assert!(ceiling_task.validate().is_ok());
}
