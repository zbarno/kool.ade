use super::*;

#[test]
fn qa_correction_is_one_shot_and_requires_new_diff_head_and_qa_request() {
    let (mut task, request) = exhausted_incomplete_desktop_task();
    assert_eq!(task.repair_attempts, 7);
    assert_eq!(task.review_history.len(), 8);
    assert_ne!(task.task_uid, task.feature_uid);
    assert_ne!(task.task_uid, task.parent_task_uid.clone().unwrap());
    assert_ne!(task.feature_uid, task.parent_task_uid.clone().unwrap());
    let auth = authorization(&task, &request);
    let mut stale_decision = auth.clone();
    stale_decision.operator_created_at_unix_ms =
        task.code_review.as_ref().unwrap().recorded_at_unix_ms;
    assert!(!task.can_authorize_qa_correction(&stale_decision));
    let mut stale_revision = auth.clone();
    stale_revision.authorized_at_revision -= 1;
    assert!(!task.can_authorize_qa_correction(&stale_revision));
    let mut malformed_context = auth.clone();
    malformed_context.operator_source_context_sha256 = "not-a-digest".into();
    assert!(!task.can_authorize_qa_correction(&malformed_context));
    let mut reused_uid = auth.clone();
    reused_uid.operator_decision_uid = task
        .consolidated_repair
        .as_ref()
        .unwrap()
        .direction_decision_uid
        .clone();
    assert!(!task.can_authorize_qa_correction(&reused_uid));
    let mut reused_message = auth.clone();
    reused_message.operator_message_id = task
        .consolidated_repair
        .as_ref()
        .unwrap()
        .source_message_id
        .clone();
    assert!(!task.can_authorize_qa_correction(&reused_message));
    let mut wrong_report = auth.clone();
    wrong_report.report_sha256 = "5".repeat(64);
    assert!(!task.can_authorize_qa_correction(&wrong_report));
    assert!(
        task.apply(
            task.revision,
            TaskEvent::AuthorizeQaCorrection {
                authorization: wrong_report,
            },
        )
        .is_err()
    );
    task.apply(
        task.revision,
        TaskEvent::AuthorizeQaCorrection {
            authorization: auth.clone(),
        },
    )
    .unwrap();
    assert_eq!(task.phase, TaskPhase::Running);
    assert!(task.code_review.is_none());
    assert!(task.has_current_qa_correction_review());
    assert_eq!(task.review_history.len(), 8);
    assert!(task.qa_execution.is_none());
    let mut tampered_in_flight_assignment = task.clone();
    tampered_in_flight_assignment
        .qa_correction_authorization
        .as_mut()
        .unwrap()
        .reviewed_diff_sha256 = "a".repeat(64);
    assert!(tampered_in_flight_assignment.validate().is_err());
    assert_eq!(
        task.qa_correction_authorization
            .as_ref()
            .unwrap()
            .report_sha256,
        "6".repeat(64)
    );
    assert_eq!(
        task.qa_correction_authorization
            .as_ref()
            .unwrap()
            .evidence_manifest_sha256,
        "7".repeat(64)
    );
    assert!(
        task.apply(
            task.revision,
            TaskEvent::AuthorizeQaCorrection {
                authorization: auth
            },
        )
        .is_err()
    );

    let old_diff = task.implementation_sha256.clone().unwrap();
    assert!(
        task.apply(
            task.revision,
            TaskEvent::ImplementationFinished {
                code_sha256: old_diff.clone(),
            },
        )
        .is_err()
    );
    task.apply(
        task.revision,
        TaskEvent::ImplementationFinished {
            code_sha256: "d".repeat(64),
        },
    )
    .unwrap();

    let mut review = receipt(
        GateActor::IndependentReviewer,
        GateDecision::Approved,
        &task.task_uid,
    );
    review.subject_sha256 = "d".repeat(64);
    review.recorded_at_unix_ms = 10;
    let new_author_run_id = id();
    let new_author_session_id = id();
    review.author_run_id = Some(new_author_run_id.clone());
    review.author_session_id = Some(new_author_session_id.clone());
    let prior_review = task.review_history.last().unwrap().clone();
    let mut reused_run = review.clone();
    reused_run.reviewer_run_id = prior_review.reviewer_run_id.clone();
    assert!(
        task.apply(
            task.revision,
            TaskEvent::CodeReview {
                receipt: reused_run,
                reviewed_head_sha: "9".repeat(40),
                review_subject_sha256: "f".repeat(64),
            },
        )
        .is_err()
    );
    let mut reused_session = review.clone();
    reused_session.reviewer_session_id = prior_review.reviewer_session_id.clone();
    assert!(
        task.apply(
            task.revision,
            TaskEvent::CodeReview {
                receipt: reused_session,
                reviewed_head_sha: "9".repeat(40),
                review_subject_sha256: "f".repeat(64),
            },
        )
        .is_err()
    );
    let stale_head = TaskEvent::CodeReview {
        receipt: review.clone(),
        reviewed_head_sha: "e".repeat(40),
        review_subject_sha256: "f".repeat(64),
    };
    assert!(task.apply(task.revision, stale_head).is_err());
    task.apply(
        task.revision,
        TaskEvent::CodeReview {
            receipt: review,
            reviewed_head_sha: "9".repeat(40),
            review_subject_sha256: "f".repeat(64),
        },
    )
    .unwrap();
    assert_eq!(task.phase, TaskPhase::AwaitingRuntimeQa);
    assert_eq!(task.review_history.len(), 9);
    let pending_qa = task.qa_execution.as_ref().unwrap();
    assert_eq!(pending_qa.status, QaExecutionStatusV1::Pending);
    assert!(pending_qa.request.is_none());
    assert!(pending_qa.result_sha256.is_none());
    let mut excess_review = receipt(
        GateActor::IndependentReviewer,
        GateDecision::Approved,
        &task.task_uid,
    );
    excess_review.subject_sha256 = "d".repeat(64);
    assert!(
        task.apply(
            task.revision,
            TaskEvent::CodeReview {
                receipt: excess_review,
                reviewed_head_sha: "a".repeat(40),
                review_subject_sha256: "1".repeat(64),
            },
        )
        .is_err()
    );

    assert!(
        task.apply(
            task.revision,
            TaskEvent::RuntimeQaRequested(request.clone())
        )
        .is_err()
    );
    let mut replacement = request;
    replacement.qa_run_id = id();
    replacement.execution_session_id = id();
    replacement.code_head_sha = "9".repeat(40);
    replacement.complete_diff_hash = "d".repeat(64);
    replacement.review_subject_sha256 = "f".repeat(64);
    replacement.author_run_id = new_author_run_id;
    replacement.author_session_id = new_author_session_id;
    task.apply(
        task.revision,
        TaskEvent::RuntimeQaRequested(replacement.clone()),
    )
    .unwrap();
    assert_eq!(
        task.qa_execution.as_ref().unwrap().request.as_ref(),
        Some(&replacement)
    );
    assert!(task.qa_execution.as_ref().unwrap().result_sha256.is_none());
    task.apply(
        task.revision,
        TaskEvent::RuntimeQaWorkerStarted {
            request_id: replacement.qa_run_id.clone(),
        },
    )
    .unwrap();
    let completion = completed_qa_event(&task, &replacement);
    task.apply(task.revision, completion).unwrap();
    assert_eq!(
        task.qa_execution.as_ref().unwrap().status,
        QaExecutionStatusV1::Completed
    );
    assert_eq!(
        task.qa_correction_authorization
            .as_ref()
            .unwrap()
            .report_sha256,
        "6".repeat(64)
    );
    task.validate().unwrap();
}
