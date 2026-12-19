use super::super::*;
use crate::core::planning_work::{
    self, TaskDecisionAuthorityReceiptV1, TaskDecisionRecordV1, Work,
};
#[path = "fixture/prior_decision.rs"]
mod prior_decision;
pub(super) use prior_decision::bind_prior_decision;

pub(super) fn exhausted_task_for_adoption(
    task_spec_sha256: &str,
    approved_plan_sha256: &str,
    planning_item_uid: &str,
) -> TaskRecord {
    use crate::core::lifecycle::{
        ConsolidatedRepairAuthorizationV1, ConsolidatedRepairReviewBindingV1, GateActor,
        GateDecision, TaskEvent,
    };

    let (mut task, mut request) = exhausted_incomplete_desktop_task();
    task.task_spec_sha256 = Some(task_spec_sha256.into());
    task.approved_plan_sha256 = approved_plan_sha256.into();
    task.planning_item_uid = Some(planning_item_uid.into());
    task.consolidated_repair
        .as_mut()
        .unwrap()
        .approved_plan_sha256 = approved_plan_sha256.into();
    request.approved_spec_hash = approved_plan_sha256.into();
    request.planning_item_uid = Some(planning_item_uid.into());
    task.qa_execution.as_mut().unwrap().request = Some(request.clone());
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
    task.apply(
        task.revision,
        TaskEvent::CodeReview {
            receipt: correction_review.clone(),
            reviewed_head_sha: "9".repeat(40),
            review_subject_sha256: "8".repeat(64),
        },
    )
    .unwrap();

    let prior = task.consolidated_repair.as_ref().unwrap().clone();
    let mut prior_review_bindings = prior.prior_review_bindings.clone();
    prior_review_bindings.push(ConsolidatedRepairReviewBindingV1 {
        review_receipt_uid: prior.review_receipt_uid.clone(),
        review_subject_sha256: prior.review_subject_sha256.clone(),
        review_diff_sha256: prior.review_diff_sha256.clone(),
        reviewed_head_sha: prior.reviewed_head_sha.clone(),
    });
    let first_repair = ConsolidatedRepairAuthorizationV1 {
        task_uid: task.task_uid.clone(),
        approved_plan_sha256: task.approved_plan_sha256.clone(),
        source_message_id: id(),
        source_context_sha256: "1".repeat(64),
        direction_decision_uid: id(),
        direction_revision: prior.direction_revision + 1,
        direction_created_at_unix_ms: 11,
        direction_sha256: "2".repeat(64),
        review_receipt_uid: correction_review.receipt_uid.clone(),
        review_subject_sha256: "8".repeat(64),
        review_diff_sha256: correction_review.subject_sha256.clone(),
        reviewed_head_sha: "9".repeat(40),
        blocking_finding_ids: vec!["synthetic-correction-finding".into()],
        authorized_at_revision: task.revision,
        consumed: false,
        prior_review_bindings,
        corrective_plan: None,
    };
    task.apply(
        task.revision,
        TaskEvent::ConsolidatedRepairAuthorized {
            authorization: first_repair.clone(),
        },
    )
    .unwrap();
    claim_and_begin_repair(&mut task, &first_repair);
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
    task.apply(
        task.revision,
        TaskEvent::CodeReview {
            receipt: final_review.clone(),
            reviewed_head_sha: "f".repeat(40),
            review_subject_sha256: "5".repeat(64),
        },
    )
    .unwrap();

    let prior = task.consolidated_repair.as_ref().unwrap().clone();
    let mut prior_review_bindings = prior.prior_review_bindings.clone();
    prior_review_bindings.push(ConsolidatedRepairReviewBindingV1 {
        review_receipt_uid: prior.review_receipt_uid.clone(),
        review_subject_sha256: prior.review_subject_sha256.clone(),
        review_diff_sha256: prior.review_diff_sha256.clone(),
        reviewed_head_sha: prior.reviewed_head_sha.clone(),
    });
    let next_repair = ConsolidatedRepairAuthorizationV1 {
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
        blocking_finding_ids: vec!["synthetic-final-finding".into()],
        authorized_at_revision: task.revision,
        consumed: false,
        prior_review_bindings,
        corrective_plan: None,
    };
    task.apply(
        task.revision,
        TaskEvent::ConsolidatedRepairAuthorized {
            authorization: next_repair.clone(),
        },
    )
    .unwrap();
    claim_and_begin_repair(&mut task, &next_repair);
    task.apply(
        task.revision,
        TaskEvent::ImplementationFinished {
            code_sha256: "f".repeat(64),
        },
    )
    .unwrap();
    assert_eq!(task.review_history.len(), 10);
    assert_eq!(task.repair_attempts, 9);
    task
}

pub(super) fn decision(
    task: &TaskRecord,
    owner: &Work,
    decision_uid: String,
    text: &str,
    created_at_unix_ms: u64,
    status: planning_work::TaskDecisionStatusV1,
) -> TaskDecisionRecordV1 {
    decision_from_parts(
        task,
        owner,
        decision_uid,
        (id(), hash(b"synthetic prior direction context")),
        text,
        created_at_unix_ms,
        status,
    )
}

pub(super) fn decision_from_parts(
    task: &TaskRecord,
    owner: &Work,
    decision_uid: String,
    source_identity: (String, String),
    text: &str,
    created_at_unix_ms: u64,
    status: planning_work::TaskDecisionStatusV1,
) -> TaskDecisionRecordV1 {
    let (source_message_id, source_context_sha256) = source_identity;
    let task_spec_sha256 = task.task_spec_sha256.clone().unwrap();
    let authorization_receipt = TaskDecisionAuthorityReceiptV1 {
        schema_version: 1,
        receipt_uid: id(),
        task_uid: task.task_uid.clone(),
        task_intent_uid: owner.uid.clone(),
        feature_uid: task.feature_uid.clone(),
        task_spec_sha256: task_spec_sha256.clone(),
        approved_plan_sha256: task.approved_plan_sha256.clone(),
        source_context_sha256: source_context_sha256.clone(),
        source_message_id: source_message_id.clone(),
        subject_sha256: hash(text.as_bytes()),
        recorded_at_unix_ms: created_at_unix_ms,
    };
    TaskDecisionRecordV1 {
        schema_version: 1,
        decision_uid,
        task_uid: task.task_uid.clone(),
        task_intent_uid: owner.uid.clone(),
        task_intent_cycle_uid: owner.task_intent_cycle_uid.clone(),
        feature_uid: task.feature_uid.clone(),
        task_spec_sha256,
        approved_plan_sha256: task.approved_plan_sha256.clone(),
        source_message_id,
        source_context_sha256,
        source: planning_work::TaskDecisionSourceV1::ExplicitImplementationDirection,
        authority: crate::core::lifecycle::GateActor::User,
        authorization_receipt,
        affected_requirement_ids: task.approved_requirement_ids.clone(),
        created_at_unix_ms,
        created_revision: owner.record_revision + 1,
        status,
        text: text.into(),
    }
}

pub(super) fn proposal(
    task: &TaskRecord,
    decision: &TaskDecisionRecordV1,
) -> (
    crate::core::lifecycle::ConsolidatedRepairAuthorizationV1,
    crate::core::lifecycle::CorrectivePlanV1,
) {
    let prior = task.consolidated_repair.as_ref().unwrap().clone();
    let review = task.code_review.as_ref().unwrap();
    let rejected_head_sha = task.reviewed_code_head_sha.clone().unwrap();
    let rejected_diff_sha256 = task.implementation_sha256.clone().unwrap();
    let rejected_subject_sha256 = task.reviewed_code_subject_sha256.clone().unwrap();
    let items = crate::core::lifecycle::CorrectivePlanItemV1::parse_direction(
        &decision.decision_uid,
        &decision.text,
    )
    .unwrap();
    let mut prior_review_bindings = prior.prior_review_bindings.clone();
    prior_review_bindings.push(crate::core::lifecycle::ConsolidatedRepairReviewBindingV1 {
        review_receipt_uid: prior.review_receipt_uid.clone(),
        review_subject_sha256: prior.review_subject_sha256.clone(),
        review_diff_sha256: prior.review_diff_sha256.clone(),
        reviewed_head_sha: prior.reviewed_head_sha.clone(),
    });
    let plan = crate::core::lifecycle::CorrectivePlanV1 {
        decision_uid: decision.decision_uid.clone(),
        source_message_id: decision.source_message_id.clone(),
        source_context_sha256: decision.source_context_sha256.clone(),
        direction_sha256: decision.authorization_receipt.subject_sha256.clone(),
        task_spec_sha256: decision.task_spec_sha256.clone(),
        approved_plan_sha256: task.approved_plan_sha256.clone(),
        rejected_head_sha: rejected_head_sha.clone(),
        rejected_diff_sha256: rejected_diff_sha256.clone(),
        rejected_subject_sha256: rejected_subject_sha256.clone(),
        rejected_receipt_uid: review.receipt_uid.clone(),
        blocking_finding_ids: vec!["synthetic-finding-terminal".into()],
        prior_review_bindings: prior_review_bindings.clone(),
        prior_grant: prior.clone(),
        items,
        failed_checklist: None,
    };
    let prior_grant_sha256 = hash(&serde_json::to_vec(&prior).unwrap());
    let authorization = crate::core::lifecycle::ConsolidatedRepairAuthorizationV1 {
        task_uid: task.task_uid.clone(),
        approved_plan_sha256: task.approved_plan_sha256.clone(),
        source_message_id: decision.source_message_id.clone(),
        source_context_sha256: decision.source_context_sha256.clone(),
        direction_decision_uid: decision.decision_uid.clone(),
        direction_revision: decision.created_revision,
        direction_created_at_unix_ms: decision.created_at_unix_ms,
        direction_sha256: decision.authorization_receipt.subject_sha256.clone(),
        review_receipt_uid: review.receipt_uid.clone(),
        review_subject_sha256: rejected_subject_sha256,
        review_diff_sha256: rejected_diff_sha256,
        reviewed_head_sha: rejected_head_sha,
        blocking_finding_ids: plan.blocking_finding_ids.clone(),
        authorized_at_revision: task.revision,
        consumed: false,
        prior_review_bindings,
        corrective_plan: Some(Box::new(crate::core::lifecycle::CorrectivePlanAnchorV1 {
            task_spec_sha256: plan.task_spec_sha256.clone(),
            prior_grant_decision_uid: prior.direction_decision_uid,
            prior_grant_sha256,
            review_history_sha256: hash(&serde_json::to_vec(&task.review_history).unwrap()),
            review_history_revision: task.revision,
            plan_items_sha256: hash(&serde_json::to_vec(&plan.items).unwrap()),
        })),
    };
    (authorization, plan)
}

pub(super) fn hash(bytes: &[u8]) -> String {
    format!("{:x}", sha2::Sha256::digest(bytes))
}

pub(super) fn assert_distinct(identities: &[&str], label_id: &str) {
    for (index, identity) in identities.iter().enumerate() {
        assert!(identities[..index].iter().all(|prior| prior != identity));
        assert_ne!(*identity, label_id);
    }
}
