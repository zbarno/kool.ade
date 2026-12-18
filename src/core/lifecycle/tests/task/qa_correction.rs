use super::*;

fn exhausted_incomplete_desktop_task() -> (TaskRecord, crate::runtime_qa::QaRunRequestV1) {
    let task_uid = id();
    let feature_uid = id();
    let planning_item_uid = id();
    let diff = "c".repeat(64);
    let head = "e".repeat(40);
    let review_subject = "b".repeat(64);
    let history = (0..8)
        .map(|index| {
            let mut prior = receipt(
                GateActor::IndependentReviewer,
                if index < 4 {
                    GateDecision::ChangesRequested
                } else {
                    GateDecision::Approved
                },
                &task_uid,
            );
            prior.subject_sha256 = ["1", "2", "3", "4", "5", "6", "7"]
                .get(index)
                .map_or_else(|| diff.clone(), |digit| digit.repeat(64));
            prior
        })
        .collect::<Vec<_>>();
    let approved = history.last().unwrap().clone();
    let prior_review_bindings = history[..3]
        .iter()
        .enumerate()
        .map(|(index, review)| ConsolidatedRepairReviewBindingV1 {
            review_receipt_uid: review.receipt_uid.clone(),
            review_subject_sha256: char::from(b'1' + index as u8).to_string().repeat(64),
            review_diff_sha256: review.subject_sha256.clone(),
            reviewed_head_sha: char::from(b'a' + index as u8).to_string().repeat(40),
        })
        .collect();
    let consumed_repair = ConsolidatedRepairAuthorizationV1 {
        task_uid: task_uid.clone(),
        approved_plan_sha256: "a".repeat(64),
        source_message_id: "previous-repair-message".into(),
        source_context_sha256: "b".repeat(64),
        direction_decision_uid: "00000000-0000-4000-8000-000000000111".into(),
        direction_revision: 2,
        direction_created_at_unix_ms: 10,
        direction_sha256: "c".repeat(64),
        review_receipt_uid: history[3].receipt_uid.clone(),
        review_subject_sha256: "4".repeat(64),
        review_diff_sha256: history[3].subject_sha256.clone(),
        reviewed_head_sha: "d".repeat(40),
        blocking_finding_ids: vec!["finding-1".into()],
        authorized_at_revision: 5,
        consumed: true,
        prior_review_bindings,
    };
    let mut task = TaskRecord {
        schema_version: 1,
        task_uid: task_uid.clone(),
        feature_uid,
        planning_item_uid: Some(planning_item_uid.clone()),
        task_spec_sha256: Some("f".repeat(64)),
        parent_task_uid: Some(id()),
        subtask_uids: Vec::new(),
        dependency_task_uids: Vec::new(),
        approved_requirement_ids: vec!["REQ-1".into()],
        phase: TaskPhase::AwaitingRuntimeQa,
        revision: 9,
        approved_plan_sha256: "a".repeat(64),
        implementation_sha256: Some(diff),
        reviewed_code_head_sha: Some(head),
        reviewed_code_subject_sha256: Some(review_subject),
        code_review: Some(approved),
        review_history: history,
        repair_attempts: 7,
        consolidated_repair: Some(consumed_repair),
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
    let mut request = qa_request(&task);
    request.planning_item_uid = Some(planning_item_uid);
    request.relevant_platforms = vec![crate::runtime_qa::QaPlatform::LinuxDesktop];
    task.qa_execution = Some(QaExecutionStateV1 {
        schema_version: 1,
        status: QaExecutionStatusV1::Blocked,
        request: Some(request.clone()),
        request_task_revision: Some(6),
        dispatch_task_revision: Some(7),
        scenario_feedback: None,
        scenario_observations: None,
        blocked_reason: Some("runtime QA outcome: Incomplete".into()),
        result_sha256: Some("6".repeat(64)),
        evidence_manifest_sha256: Some("7".repeat(64)),
        reviewer_execution_id: None,
        reviewer_session_id: None,
        applicability: None,
    });
    task.validate().unwrap();
    (task, request)
}

fn authorization(
    task: &TaskRecord,
    request: &crate::runtime_qa::QaRunRequestV1,
) -> QaCorrectionAuthorizationV1 {
    let review = task.code_review.as_ref().unwrap();
    QaCorrectionAuthorizationV1 {
        task_uid: task.task_uid.clone(),
        approved_plan_sha256: task.approved_plan_sha256.clone(),
        qa_run_id: request.qa_run_id.clone(),
        report_sha256: "6".repeat(64),
        evidence_manifest_sha256: "7".repeat(64),
        review_receipt_uid: review.receipt_uid.clone(),
        review_subject_sha256: task.reviewed_code_subject_sha256.clone().unwrap(),
        reviewed_head_sha: task.reviewed_code_head_sha.clone().unwrap(),
        reviewed_diff_sha256: task.implementation_sha256.clone().unwrap(),
        operator_decision_uid: id(),
        operator_message_id: id(),
        operator_created_at_unix_ms: review.recorded_at_unix_ms + 1,
        operator_source_context_sha256: "9".repeat(64),
        direction_sha256: "8".repeat(64),
        authorized_at_revision: task.revision,
    }
}

#[test]
fn post_qa_changes_requested_allows_one_fresh_consolidated_repair_and_review() {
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
    };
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
    assert!(!task.can_receive_consolidated_repair_approval());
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
    let new_author_run_id = id();
    let new_author_session_id = id();
    review.author_run_id = Some(new_author_run_id.clone());
    review.author_session_id = Some(new_author_session_id.clone());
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
