use super::*;

pub(super) fn exhausted_incomplete_desktop_task() -> (TaskRecord, crate::runtime_qa::QaRunRequestV1)
{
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
            prior.recorded_at_unix_ms = index as u64 + 1;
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
        direction_created_at_unix_ms: 5,
        direction_sha256: "c".repeat(64),
        review_receipt_uid: history[3].receipt_uid.clone(),
        review_subject_sha256: "4".repeat(64),
        review_diff_sha256: history[3].subject_sha256.clone(),
        reviewed_head_sha: "d".repeat(40),
        blocking_finding_ids: vec!["finding-1".into()],
        authorized_at_revision: 5,
        consumed: true,
        prior_review_bindings,
        corrective_plan: None,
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

pub(super) fn authorization(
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

pub(super) fn claim_and_begin_repair(
    task: &mut TaskRecord,
    authorization: &ConsolidatedRepairAuthorizationV1,
) {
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
}
