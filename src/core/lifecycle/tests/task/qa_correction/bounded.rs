use super::*;

#[path = "bounded/ceiling.rs"]
pub(crate) mod ceiling;

#[test]
fn post_qa_changes_requested_allows_bounded_fresh_consolidated_repairs() {
    let (mut task, request) = exhausted_incomplete_desktop_task();
    let qa_authorization = authorization(&task, &request);
    task.apply(
        task.revision,
        TaskEvent::AuthorizeQaCorrection {
            authorization: qa_authorization,
        },
    )
    .unwrap();
    task.apply(
        task.revision,
        TaskEvent::ImplementationFinished {
            code_sha256: "d".repeat(64),
        },
    )
    .unwrap();
    let mut correction_review = receipt(
        GateActor::IndependentReviewer,
        GateDecision::ChangesRequested,
        &task.task_uid,
    );
    correction_review.subject_sha256 = "d".repeat(64);
    correction_review.recorded_at_unix_ms = 10;
    correction_review.reviewer_run_id = Some(id());
    correction_review.reviewer_session_id = Some(id());
    let correction_head = "9".repeat(40);
    let correction_subject = "8".repeat(64);
    task.apply(
        task.revision,
        TaskEvent::CodeReview {
            receipt: correction_review.clone(),
            reviewed_head_sha: correction_head.clone(),
            review_subject_sha256: correction_subject.clone(),
        },
    )
    .unwrap();
    assert_eq!(task.review_history.len(), 9);
    assert!(task.can_receive_consolidated_repair_approval());

    let prior = task.consolidated_repair.as_ref().unwrap().clone();
    let mut prior_review_bindings = prior.prior_review_bindings.clone();
    prior_review_bindings.push(ConsolidatedRepairReviewBindingV1 {
        review_receipt_uid: prior.review_receipt_uid.clone(),
        review_subject_sha256: prior.review_subject_sha256.clone(),
        review_diff_sha256: prior.review_diff_sha256.clone(),
        reviewed_head_sha: prior.reviewed_head_sha.clone(),
    });
    let authorization = ConsolidatedRepairAuthorizationV1 {
        task_uid: task.task_uid.clone(),
        approved_plan_sha256: task.approved_plan_sha256.clone(),
        source_message_id: id(),
        source_context_sha256: "1".repeat(64),
        direction_decision_uid: id(),
        direction_revision: prior.direction_revision + 1,
        direction_created_at_unix_ms: correction_review.recorded_at_unix_ms + 1,
        direction_sha256: "2".repeat(64),
        review_receipt_uid: correction_review.receipt_uid.clone(),
        review_subject_sha256: correction_subject,
        review_diff_sha256: correction_review.subject_sha256.clone(),
        reviewed_head_sha: correction_head.clone(),
        blocking_finding_ids: vec!["finding-fresh".into()],
        authorized_at_revision: task.revision,
        consumed: false,
        prior_review_bindings,
        corrective_plan: None,
    };
    let mut unauthorized_extra_attempt = task.clone();
    unauthorized_extra_attempt.qa_correction_authorization = None;
    unauthorized_extra_attempt.repair_attempts = task.repair_attempts + 1;
    let mut consumed_authorization = authorization.clone();
    consumed_authorization.consumed = true;
    unauthorized_extra_attempt.consolidated_repair = Some(consumed_authorization);
    assert!(!unauthorized_extra_attempt.can_begin_consolidated_repair());

    let mut six_repair_history = task.clone();
    six_repair_history.repair_attempts = 6;
    six_repair_history
        .consolidated_repair
        .as_mut()
        .unwrap()
        .prior_review_bindings
        .remove(0);
    assert!(six_repair_history.validate().is_ok());
    assert!(!six_repair_history.can_receive_consolidated_repair_approval());
    let mut six_repair_authorization = authorization.clone();
    six_repair_authorization.prior_review_bindings.remove(0);
    assert!(!six_repair_history.can_authorize_consolidated_repair(&six_repair_authorization));

    let mut stale_authorization = authorization.clone();
    stale_authorization.authorized_at_revision = task
        .qa_correction_authorization
        .as_ref()
        .unwrap()
        .authorized_at_revision;
    assert!(!task.can_authorize_consolidated_repair(&stale_authorization));
    task.apply(
        task.revision,
        TaskEvent::ConsolidatedRepairAuthorized {
            authorization: authorization.clone(),
        },
    )
    .unwrap();
    assert!(!task.can_receive_consolidated_repair_approval());
    assert!(
        task.apply(
            task.revision,
            TaskEvent::ConsolidatedRepairAuthorized {
                authorization: authorization.clone(),
            },
        )
        .is_err()
    );
    claim_and_begin_repair(&mut task, &authorization);
    assert_eq!(task.repair_attempts, 8);
    assert_eq!(task.review_history.len(), 9);
    assert!(!task.has_active_qa_correction());

    task.apply(
        task.revision,
        TaskEvent::ImplementationFinished {
            code_sha256: "e".repeat(64),
        },
    )
    .unwrap();
    let mut final_review = receipt(
        GateActor::IndependentReviewer,
        GateDecision::ChangesRequested,
        &task.task_uid,
    );
    final_review.subject_sha256 = "e".repeat(64);
    final_review.recorded_at_unix_ms = 12;
    final_review.reviewer_run_id = Some(id());
    final_review.reviewer_session_id = Some(id());
    assert_ne!(
        final_review.reviewer_run_id,
        correction_review.reviewer_run_id
    );
    assert_ne!(
        final_review.reviewer_session_id,
        correction_review.reviewer_session_id
    );
    assert!(
        task.apply(
            task.revision,
            TaskEvent::CodeReview {
                receipt: final_review.clone(),
                reviewed_head_sha: correction_head,
                review_subject_sha256: "5".repeat(64),
            },
        )
        .is_err()
    );
    let qa_receipt = &task.review_history[7];
    let mut reused_run_receipt = final_review.clone();
    reused_run_receipt.reviewer_run_id = qa_receipt.reviewer_run_id.clone();
    let mut reused_run_task = task.clone();
    assert!(
        reused_run_task
            .apply(
                reused_run_task.revision,
                TaskEvent::CodeReview {
                    receipt: reused_run_receipt,
                    reviewed_head_sha: "f".repeat(40),
                    review_subject_sha256: "5".repeat(64),
                },
            )
            .is_err()
    );
    let mut reused_session_receipt = final_review.clone();
    reused_session_receipt.reviewer_session_id = qa_receipt.reviewer_session_id.clone();
    let mut reused_session_task = task.clone();
    assert!(
        reused_session_task
            .apply(
                reused_session_task.revision,
                TaskEvent::CodeReview {
                    receipt: reused_session_receipt,
                    reviewed_head_sha: "f".repeat(40),
                    review_subject_sha256: "5".repeat(64),
                },
            )
            .is_err()
    );
    task.apply(
        task.revision,
        TaskEvent::CodeReview {
            receipt: final_review.clone(),
            reviewed_head_sha: "f".repeat(40),
            review_subject_sha256: "5".repeat(64),
        },
    )
    .unwrap();
    assert_eq!(task.review_history.len(), 10);
    assert_eq!(task.repair_attempts, 8);
    assert_eq!(
        task.review_history[8].receipt_uid,
        task.consolidated_repair
            .as_ref()
            .unwrap()
            .review_receipt_uid
    );
    assert_eq!(
        task.review_history[8].decision,
        GateDecision::ChangesRequested
    );
    assert!(task.can_receive_consolidated_repair_approval());
    assert!(task.validate().is_ok());
    let mut tampered_tenth_receipt = task.clone();
    tampered_tenth_receipt.review_history[9].subject_sha256 = "a".repeat(64);
    assert!(tampered_tenth_receipt.validate().is_err());
    let mut stale_saved_history = task.clone();
    stale_saved_history
        .consolidated_repair
        .as_mut()
        .unwrap()
        .authorized_at_revision = stale_saved_history
        .qa_correction_authorization
        .as_ref()
        .unwrap()
        .authorized_at_revision;
    assert!(stale_saved_history.validate().is_err());

    let prior = task.consolidated_repair.as_ref().unwrap().clone();
    let mut prior_review_bindings = prior.prior_review_bindings.clone();
    prior_review_bindings.push(ConsolidatedRepairReviewBindingV1 {
        review_receipt_uid: prior.review_receipt_uid.clone(),
        review_subject_sha256: prior.review_subject_sha256.clone(),
        review_diff_sha256: prior.review_diff_sha256.clone(),
        reviewed_head_sha: prior.reviewed_head_sha.clone(),
    });
    let next_authorization = ConsolidatedRepairAuthorizationV1 {
        task_uid: task.task_uid.clone(),
        approved_plan_sha256: task.approved_plan_sha256.clone(),
        source_message_id: id(),
        source_context_sha256: "3".repeat(64),
        direction_decision_uid: id(),
        direction_revision: prior.direction_revision + 1,
        direction_created_at_unix_ms: final_review.recorded_at_unix_ms + 1,
        direction_sha256: "4".repeat(64),
        review_receipt_uid: final_review.receipt_uid.clone(),
        review_subject_sha256: "5".repeat(64),
        review_diff_sha256: final_review.subject_sha256.clone(),
        reviewed_head_sha: "f".repeat(40),
        blocking_finding_ids: vec!["finding-next".into()],
        authorized_at_revision: task.revision,
        consumed: false,
        prior_review_bindings,
        corrective_plan: None,
    };
    let mut duplicate_binding = next_authorization.clone();
    let existing_binding = duplicate_binding.prior_review_bindings[0].clone();
    duplicate_binding
        .prior_review_bindings
        .push(existing_binding);
    assert!(!task.can_authorize_consolidated_repair(&duplicate_binding));
    assert!(task.can_authorize_consolidated_repair(&next_authorization));
    task.apply(
        task.revision,
        TaskEvent::ConsolidatedRepairAuthorized {
            authorization: next_authorization.clone(),
        },
    )
    .unwrap();
    let mut tampered_intermediate_history = task.clone();
    tampered_intermediate_history.review_history[8].subject_sha256 = "b".repeat(64);
    assert!(tampered_intermediate_history.validate().is_err());
    let mut displaced_old_history = task.clone();
    displaced_old_history.review_history.swap(0, 1);
    assert!(displaced_old_history.validate().is_err());
    claim_and_begin_repair(&mut task, &next_authorization);
    assert!(task.code_review.is_none());
    let mut tampered_claimed_history = task.clone();
    tampered_claimed_history.review_history[8].subject_sha256 = "c".repeat(64);
    assert!(tampered_claimed_history.validate().is_err());
    task.apply(
        task.revision,
        TaskEvent::ImplementationFinished {
            code_sha256: "f".repeat(64),
        },
    )
    .unwrap();
    ceiling::assert_repair_attempt_ceiling(task.clone());

    let mut eleventh_review = receipt(
        GateActor::IndependentReviewer,
        GateDecision::Approved,
        &task.task_uid,
    );
    eleventh_review.subject_sha256 = "f".repeat(64);
    eleventh_review.recorded_at_unix_ms = 14;
    eleventh_review.reviewer_run_id = Some(id());
    eleventh_review.reviewer_session_id = Some(id());
    task.apply(
        task.revision,
        TaskEvent::CodeReview {
            receipt: eleventh_review,
            reviewed_head_sha: "0".repeat(40),
            review_subject_sha256: "6".repeat(64),
        },
    )
    .unwrap();
    assert_eq!(task.review_history.len(), 11);
    assert_eq!(task.repair_attempts, 9);
    assert!(task.validate().is_ok());
    assert!(!task.can_receive_consolidated_repair_approval());
    assert!(
        task.apply(
            task.revision,
            TaskEvent::CodeReview {
                receipt: final_review,
                reviewed_head_sha: "c".repeat(40),
                review_subject_sha256: "f".repeat(64),
            },
        )
        .is_err()
    );
}
