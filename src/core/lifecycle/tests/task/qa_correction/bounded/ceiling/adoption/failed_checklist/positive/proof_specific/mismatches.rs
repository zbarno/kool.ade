use crate::core::lifecycle::{CorrectivePlanV1, TaskRecord, plan_items_sha256};

pub(super) fn rejects_rehashed_nested_mismatches(task: &TaskRecord) {
    assert!(task.validate().is_ok());
    let plan = task.corrective_plan.as_ref().unwrap();
    let failed = plan.failed_checklist.as_ref().unwrap();
    let oldest_plan = &failed
        .prior_plan
        .failed_checklist
        .as_ref()
        .unwrap()
        .prior_plan;
    let prior_rejection_uid = oldest_plan.rejected_receipt_uid.as_str();
    let prior_rejection_at = task
        .review_history
        .iter()
        .find(|receipt| receipt.receipt_uid == prior_rejection_uid)
        .unwrap()
        .recorded_at_unix_ms;
    let prior_grant_review_uid = oldest_plan.prior_grant.review_receipt_uid.as_str();
    let prior_grant_review_at = task
        .review_history
        .iter()
        .find(|receipt| receipt.receipt_uid == prior_grant_review_uid)
        .unwrap()
        .recorded_at_unix_ms;

    rejects_rehashed_mismatch(task, |plan| {
        nested_failed(plan).rejected_subject_sha256 = "9".repeat(64);
    });
    rejects_rehashed_mismatch(task, |plan| {
        nested_failed(plan).rejected_head_sha = "4".repeat(40);
    });
    rejects_rehashed_mismatch(task, |plan| {
        nested_failed(plan).revised_decision_uid = uuid::Uuid::new_v4().to_string();
    });
    rejects_rehashed_mismatch(task, |plan| {
        plan.failed_checklist.as_mut().unwrap().prior_plan.items[1]
            .instruction
            .push_str(" altered");
    });
    rejects_rehashed_mismatch(task, |plan| {
        let grant = oldest_prior_grant(plan);
        grant.direction_created_at_unix_ms = prior_grant_review_at;
    });
    rejects_rehashed_mismatch(task, |plan| {
        oldest_prior_grant(plan).direction_created_at_unix_ms = prior_rejection_at;
    });
    rejects_rehashed_mismatch(task, |plan| {
        oldest_prior_grant(plan).consumed = false;
    });
    rejects_rehashed_mismatch(task, |plan| {
        oldest_prior_grant(plan).task_uid = uuid::Uuid::new_v4().to_string();
    });
    rejects_rehashed_mismatch(task, |plan| {
        oldest_prior_grant(plan).approved_plan_sha256 = "f".repeat(64);
    });
    rejects_rehashed_mismatch(task, |plan| {
        let anchor = plan.prior_grant.corrective_plan.clone();
        oldest_prior_grant(plan).corrective_plan = anchor;
    });
}

fn rejects_rehashed_mismatch(task: &TaskRecord, mutate: impl FnOnce(&mut CorrectivePlanV1)) {
    let mut tampered = task.clone();
    mutate(tampered.corrective_plan.as_mut().unwrap());
    rehash_nested_plan(tampered.corrective_plan.as_mut().unwrap());
    let plan = tampered.corrective_plan.as_ref().unwrap();
    let grant_anchor = tampered
        .consolidated_repair
        .as_mut()
        .unwrap()
        .corrective_plan
        .as_mut()
        .unwrap();
    grant_anchor.prior_grant_sha256 = sha256(&serde_json::to_vec(&plan.prior_grant).unwrap());
    grant_anchor.plan_items_sha256 =
        plan_items_sha256(&plan.items, plan.failed_checklist.as_deref()).unwrap();
    assert!(tampered.validate().is_err());
}

fn nested_failed(
    plan: &mut CorrectivePlanV1,
) -> &mut crate::core::lifecycle::FailedChecklistRemediationV1 {
    plan.failed_checklist
        .as_mut()
        .unwrap()
        .prior_plan
        .failed_checklist
        .as_mut()
        .unwrap()
}

fn oldest_prior_grant(
    plan: &mut CorrectivePlanV1,
) -> &mut crate::core::lifecycle::ConsolidatedRepairAuthorizationV1 {
    &mut nested_failed(plan).prior_plan.prior_grant
}

fn rehash_nested_plan(plan: &mut CorrectivePlanV1) {
    if let Some(failed) = plan.failed_checklist.as_mut() {
        rehash_nested_plan(&mut failed.prior_plan);
        let prior_grant_hash = sha256(&serde_json::to_vec(&failed.prior_plan.prior_grant).unwrap());
        let items_hash = plan_items_sha256(
            &failed.prior_plan.items,
            failed.prior_plan.failed_checklist.as_deref(),
        )
        .unwrap();
        if let Some(anchor) = plan.prior_grant.corrective_plan.as_mut() {
            anchor.prior_grant_sha256 = prior_grant_hash;
            anchor.plan_items_sha256 = items_hash;
        }
    }
}

fn sha256(bytes: &[u8]) -> String {
    use sha2::Digest as _;
    format!("{:x}", sha2::Sha256::digest(bytes))
}
