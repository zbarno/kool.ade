use super::*;

#[path = "ceiling/adoption.rs"]
pub(crate) mod adoption;

pub(super) fn assert_repair_attempt_ceiling(ceiling_task: TaskRecord) {
    let mut task = repair_attempt_ceiling_task(ceiling_task);
    assert_corrective_plan_is_one_shot(&mut task);
}

fn repair_attempt_ceiling_task(mut ceiling_task: TaskRecord) -> TaskRecord {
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
        corrective_plan: None,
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
    assert!(ceiling_task.can_offer_corrective_plan());
    assert!(ceiling_task.validate().is_ok());
    ceiling_task
}

fn assert_corrective_plan_is_one_shot(task: &mut TaskRecord) {
    use sha2::Digest as _;

    let prior = task.consolidated_repair.as_ref().unwrap().clone();
    let rejected = task.code_review.as_ref().unwrap().clone();
    let mut preserved = prior.prior_review_bindings.clone();
    preserved.push(ConsolidatedRepairReviewBindingV1 {
        review_receipt_uid: prior.review_receipt_uid.clone(),
        review_subject_sha256: prior.review_subject_sha256.clone(),
        review_diff_sha256: prior.review_diff_sha256.clone(),
        reviewed_head_sha: prior.reviewed_head_sha.clone(),
    });
    let items = vec![
        CorrectivePlanItemV1 {
            item_uid: id(),
            instruction: "Address the new blocking finding".into(),
        },
        CorrectivePlanItemV1 {
            item_uid: id(),
            instruction: "Preserve the existing authorization gates".into(),
        },
    ];
    let plan = CorrectivePlanV1 {
        decision_uid: id(),
        source_message_id: id(),
        source_context_sha256: "2".repeat(64),
        direction_sha256: "3".repeat(64),
        task_spec_sha256: task.task_spec_sha256.clone().unwrap(),
        approved_plan_sha256: task.approved_plan_sha256.clone(),
        rejected_head_sha: task.reviewed_code_head_sha.clone().unwrap(),
        rejected_diff_sha256: task.implementation_sha256.clone().unwrap(),
        rejected_subject_sha256: task.reviewed_code_subject_sha256.clone().unwrap(),
        rejected_receipt_uid: rejected.receipt_uid.clone(),
        blocking_finding_ids: vec!["finding-new".into()],
        prior_review_bindings: preserved,
        prior_grant: prior.clone(),
        items,
        failed_checklist: None,
    };
    let prior_grant_sha256 = format!(
        "{:x}",
        sha2::Sha256::digest(serde_json::to_vec(&prior).unwrap())
    );
    let review_history_sha256 = format!(
        "{:x}",
        sha2::Sha256::digest(serde_json::to_vec(&task.review_history).unwrap())
    );
    let plan_items_sha256 = format!(
        "{:x}",
        sha2::Sha256::digest(serde_json::to_vec(&plan.items).unwrap())
    );
    let authorization = ConsolidatedRepairAuthorizationV1 {
        task_uid: task.task_uid.clone(),
        approved_plan_sha256: task.approved_plan_sha256.clone(),
        source_message_id: plan.source_message_id.clone(),
        source_context_sha256: plan.source_context_sha256.clone(),
        direction_decision_uid: plan.decision_uid.clone(),
        direction_revision: prior.direction_revision + 1,
        direction_created_at_unix_ms: rejected.recorded_at_unix_ms + 1,
        direction_sha256: plan.direction_sha256.clone(),
        review_receipt_uid: rejected.receipt_uid.clone(),
        review_subject_sha256: plan.rejected_subject_sha256.clone(),
        review_diff_sha256: plan.rejected_diff_sha256.clone(),
        reviewed_head_sha: plan.rejected_head_sha.clone(),
        blocking_finding_ids: plan.blocking_finding_ids.clone(),
        authorized_at_revision: task.revision,
        consumed: false,
        prior_review_bindings: plan.prior_review_bindings.clone(),
        corrective_plan: Some(Box::new(CorrectivePlanAnchorV1 {
            task_spec_sha256: plan.task_spec_sha256.clone(),
            prior_grant_decision_uid: prior.direction_decision_uid.clone(),
            prior_grant_sha256,
            review_history_sha256,
            review_history_revision: task.revision,
            plan_items_sha256,
        })),
    };
    assert!(task.can_adopt_corrective_plan(&authorization, &plan));
    let mut tampered = authorization.clone();
    tampered.corrective_plan.as_mut().unwrap().plan_items_sha256 = "f".repeat(64);
    assert!(!task.can_adopt_corrective_plan(&tampered, &plan));
    let mut stale = authorization.clone();
    stale.authorized_at_revision -= 1;
    assert!(!task.can_adopt_corrective_plan(&stale, &plan));
    task.apply(
        task.revision,
        TaskEvent::CorrectivePlanAdopted {
            authorization: Box::new(authorization.clone()),
            plan: Box::new(plan.clone()),
        },
    )
    .unwrap();
    assert!(
        task.apply(
            task.revision,
            TaskEvent::CorrectivePlanAdopted {
                authorization: Box::new(authorization.clone()),
                plan: Box::new(plan.clone()),
            },
        )
        .is_err()
    );
    let mut tampered_plan = task.clone();
    tampered_plan.corrective_plan.as_mut().unwrap().items[0].instruction =
        "altered after adoption".into();
    assert!(tampered_plan.validate().is_err());
    let mut tampered_source = task.clone();
    tampered_source
        .corrective_plan
        .as_mut()
        .unwrap()
        .source_context_sha256 = "e".repeat(64);
    assert!(tampered_source.validate().is_err());
    let mut tampered_blockers = task.clone();
    tampered_blockers
        .corrective_plan
        .as_mut()
        .unwrap()
        .blocking_finding_ids
        .push("finding-extra".into());
    assert!(tampered_blockers.validate().is_err());
    let mut tampered_prior_grant = task.clone();
    tampered_prior_grant
        .corrective_plan
        .as_mut()
        .unwrap()
        .prior_grant
        .source_message_id = id();
    assert!(tampered_prior_grant.validate().is_err());
    let mut tampered_chain = task.clone();
    tampered_chain
        .corrective_plan
        .as_mut()
        .unwrap()
        .prior_review_bindings
        .swap(0, 1);
    assert!(tampered_chain.validate().is_err());
    let mut ordinary = authorization.clone();
    ordinary.corrective_plan = None;
    assert!(!task.can_authorize_consolidated_repair(&ordinary));
    assert!(
        task.clone()
            .apply(
                task.revision,
                TaskEvent::ConsolidatedRepairAuthorized {
                    authorization: ordinary,
                },
            )
            .is_err()
    );
    assert!(!task.can_receive_consolidated_repair_approval());
    assert!(!task.can_offer_corrective_plan());
    assert!(!task.can_authorize_consolidated_repair(&authorization));
    assert!(task.can_dispatch_consolidated_repair(
        &plan.rejected_subject_sha256,
        &plan.rejected_head_sha,
        false,
    ));
    task.apply(
        task.revision,
        TaskEvent::ConsolidatedRepairDispatchClaimed {
            review_subject_sha256: plan.rejected_subject_sha256.clone(),
            reviewed_head_sha: plan.rejected_head_sha.clone(),
            blocking_finding_ids: plan.blocking_finding_ids.clone(),
        },
    )
    .unwrap();
    task.apply(task.revision, TaskEvent::BeginConsolidatedRepair)
        .unwrap();
    task.apply(
        task.revision,
        TaskEvent::ImplementationFinished {
            code_sha256: "b".repeat(64),
        },
    )
    .unwrap();
    let mut next_review = receipt(
        GateActor::IndependentReviewer,
        GateDecision::ChangesRequested,
        &task.task_uid,
    );
    next_review.subject_sha256 = "b".repeat(64);
    next_review.recorded_at_unix_ms += 100;
    next_review.reviewer_run_id = Some(id());
    next_review.reviewer_session_id = Some(id());
    task.apply(
        task.revision,
        TaskEvent::CodeReview {
            receipt: next_review.clone(),
            reviewed_head_sha: "2".repeat(40),
            review_subject_sha256: "d".repeat(64),
        },
    )
    .unwrap();
    assert_eq!(task.review_history.len(), 13);
    assert_eq!(task.review_history.last(), Some(&next_review));
    assert_eq!(task.phase, TaskPhase::Repairing);
    assert!(!task.can_receive_consolidated_repair_approval());
    assert!(!task.can_begin_consolidated_repair());
    assert!(!task.can_dispatch_consolidated_repair(
        &plan.rejected_subject_sha256,
        &plan.rejected_head_sha,
        true,
    ));
    assert!(!task.can_authorize_consolidated_repair(&authorization));
    assert!(task.validate().is_ok());
}
