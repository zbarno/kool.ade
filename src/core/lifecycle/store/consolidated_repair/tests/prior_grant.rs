use super::{Fixture, fixture_records, id, validate_direction};
use crate::core::{
    lifecycle::{ConsolidatedRepairAuthorizationV1, CorrectivePlanAnchorV1},
    planning_work::{TaskDecisionStatusV1, TaskIntentCycleV1, Work, WorkKind, WorkStatus},
};

fn adopted_plan_fixture(same_owner: bool) -> bool {
    use sha2::Digest as _;

    let fixture = Fixture::new();
    let store = fixture.store();
    let (mut task, mut current_auth, root) = fixture_records();
    let current = root.task_decisions[0].clone();
    let owner_uid = if same_owner { root.uid.clone() } else { id() };
    let prior_cycle_uid = owner_uid.clone();
    let prior_text = "earlier operator direction";
    let prior_context_sha256 = "8".repeat(64);
    let prior_message_id = "synthetic-prior-message";
    let prior_decision_uid = id();
    let mut prior_decision = current;
    prior_decision.decision_uid = prior_decision_uid.clone();
    prior_decision.task_intent_uid = owner_uid.clone();
    prior_decision.task_intent_cycle_uid = Some(prior_cycle_uid.clone());
    prior_decision.authorization_receipt.receipt_uid = id();
    prior_decision.source_message_id = prior_message_id.into();
    prior_decision.source_context_sha256 = prior_context_sha256.clone();
    prior_decision.authorization_receipt.task_intent_uid = owner_uid.clone();
    prior_decision.authorization_receipt.source_message_id = prior_message_id.into();
    prior_decision.authorization_receipt.source_context_sha256 = prior_context_sha256.clone();
    prior_decision.authorization_receipt.subject_sha256 =
        format!("{:x}", sha2::Sha256::digest(prior_text.as_bytes()));
    prior_decision.authorization_receipt.recorded_at_unix_ms = 1;
    prior_decision.created_at_unix_ms = 1;
    prior_decision.created_revision = 3;
    prior_decision.status = TaskDecisionStatusV1::Superseded;
    prior_decision.text = prior_text.into();

    let mut prior_owner = if same_owner {
        root.clone()
    } else {
        let mut owner = Work::new(
            "synthetic-prior-root".into(),
            "Synthetic prior root".into(),
            "Synthetic request".into(),
            "Synthetic detail".into(),
        );
        owner.uid = owner_uid.clone();
        owner.key = format!("task:{owner_uid}");
        owner.kind = WorkKind::Feature;
        owner.status = WorkStatus::InProgress;
        owner.feature_uid = Some(task.feature_uid.clone());
        owner.task_intent_uid = Some(owner_uid.clone());
        owner.task_intent_cycle_uid = Some(prior_cycle_uid.clone());
        owner.task_intent_cycles.push(TaskIntentCycleV1 {
            uid: prior_cycle_uid,
            sequence: 1,
            goal: "Synthetic prior goal".into(),
            work_uid: owner_uid.clone(),
            started_at_ms: None,
        });
        owner
    };
    prior_owner.task_decisions.push(prior_decision.clone());
    let prior = ConsolidatedRepairAuthorizationV1 {
        task_uid: task.task_uid.clone(),
        approved_plan_sha256: task.approved_plan_sha256.clone(),
        source_message_id: prior_decision.source_message_id.clone(),
        source_context_sha256: prior_decision.source_context_sha256.clone(),
        direction_decision_uid: prior_decision_uid.clone(),
        direction_revision: prior_decision.created_revision,
        direction_created_at_unix_ms: prior_decision.created_at_unix_ms,
        direction_sha256: prior_decision.authorization_receipt.subject_sha256.clone(),
        review_receipt_uid: id(),
        review_subject_sha256: "6".repeat(64),
        review_diff_sha256: "7".repeat(64),
        reviewed_head_sha: "a".repeat(40),
        blocking_finding_ids: vec!["synthetic-finding".into()],
        authorized_at_revision: 3,
        consumed: true,
        prior_review_bindings: Vec::new(),
        corrective_plan: None,
    };
    let prior_hash = format!(
        "{:x}",
        sha2::Sha256::digest(serde_json::to_vec(&prior).unwrap())
    );
    task.consolidated_repair = Some(prior);
    current_auth.corrective_plan = Some(Box::new(CorrectivePlanAnchorV1 {
        task_spec_sha256: task.task_spec_sha256.clone().unwrap(),
        prior_grant_decision_uid: prior_decision_uid,
        prior_grant_sha256: prior_hash,
        review_history_sha256: "2".repeat(64),
        review_history_revision: task.revision,
        plan_items_sha256: "3".repeat(64),
    }));
    let work = if same_owner {
        vec![prior_owner]
    } else {
        vec![root, prior_owner]
    };
    crate::core::planning_work::save(&store, &work).unwrap();
    validate_direction(&store, &task, &current_auth).is_ok()
}

#[test]
fn corrective_plan_prior_grant_must_belong_to_the_current_owner() {
    assert!(adopted_plan_fixture(true));
    assert!(!adopted_plan_fixture(false));
}
