use super::*;
use crate::core::{
    lifecycle::{ConsolidatedRepairAuthorizationV1, GateActor, TaskPhase, TaskRecord},
    planning_work::{
        TaskDecisionAuthorityReceiptV1, TaskDecisionSourceV1, TaskDecisionStatusV1, Work,
    },
};

#[path = "grant_generations/nested_alias_proof.rs"]
mod nested_alias_proof;

#[test]
fn dispatch_accepts_three_distinct_grant_generations() {
    let task = task();
    let (root, grants) = grant_generations(&task, 3);

    validate_grant_generations_for_owner(
        &[root],
        &task,
        &[&grants[0], &grants[1], &grants[2]],
        None,
        false,
    )
    .unwrap();
}

#[test]
fn dispatch_rejects_a_modified_prior_grant_binding() {
    let task = task();
    let (root, mut grants) = grant_generations(&task, 3);
    grants[1].direction_sha256 = "0".repeat(64);

    assert!(
        validate_grant_generations_for_owner(
            &[root],
            &task,
            &[&grants[0], &grants[1], &grants[2]],
            None,
            false,
        )
        .is_err()
    );
}

#[test]
fn adoption_rejects_a_missing_oldest_direction() {
    let task = task();
    let (mut root, grants) = grant_generations(&task, 3);
    root.task_decisions.remove(0);

    assert!(
        validate_grant_generations_for_owner(
            &[root],
            &task,
            &[&grants[2], &grants[1], &grants[0]],
            None,
            false,
        )
        .is_err()
    );
}

#[test]
fn dispatch_rejects_an_oldest_direction_moved_to_another_intent() {
    let task = task();
    let (mut root, grants) = grant_generations(&task, 3);
    let mut moved = root.task_decisions.remove(0);
    let moved_root_uid = id();
    let moved_cycle_uid = id();
    moved.task_intent_uid = moved_root_uid.clone();
    moved.task_intent_cycle_uid = Some(moved_cycle_uid.clone());
    moved.authorization_receipt.task_intent_uid = moved_root_uid.clone();
    let mut other_root = new_root(&task, &moved_root_uid, &moved_cycle_uid);
    other_root.task_decisions.push(moved);

    assert!(
        validate_grant_generations_for_owner(
            &[root, other_root],
            &task,
            &[&grants[2], &grants[1], &grants[0]],
            None,
            false,
        )
        .is_err()
    );
}

fn grant_generations(
    task: &TaskRecord,
    count: u64,
) -> (Work, Vec<ConsolidatedRepairAuthorizationV1>) {
    let root_uid = id();
    let cycle_uid = id();
    let mut root = new_root(task, &root_uid, &cycle_uid);
    let grants = (1..=count)
        .map(|generation| {
            let input = DecisionFixture {
                root_uid: root_uid.clone(),
                cycle_uid: cycle_uid.clone(),
                decision_uid: id(),
                source_message_id: format!("synthetic-message-{generation}"),
                source_context_sha256: "a".repeat(64),
                text: format!("Synthetic explicit direction generation {generation}"),
                generation,
            };
            let direction_sha256 = sha256(&input.text);
            let decision = decision(task, &input, &direction_sha256);
            root.task_decisions.push(decision);
            grant(
                &task.task_uid,
                &input.decision_uid,
                &input.source_message_id,
                &input.source_context_sha256,
                &direction_sha256,
                generation,
            )
        })
        .collect();
    (root, grants)
}

fn new_root(task: &TaskRecord, root_uid: &str, cycle_uid: &str) -> Work {
    let mut root = Work::new(
        format!("task:{root_uid}"),
        "Synthetic root".into(),
        "Synthetic goal".into(),
        "Synthetic detail".into(),
    );
    root.uid = root_uid.to_owned();
    root.feature_uid = Some(task.feature_uid.clone());
    root.task_intent_cycle_uid = Some(cycle_uid.to_owned());
    root
}

struct DecisionFixture {
    root_uid: String,
    cycle_uid: String,
    decision_uid: String,
    source_message_id: String,
    source_context_sha256: String,
    text: String,
    generation: u64,
}

fn decision(
    task: &TaskRecord,
    input: &DecisionFixture,
    direction_sha256: &str,
) -> crate::core::planning_work::TaskDecisionRecordV1 {
    crate::core::planning_work::TaskDecisionRecordV1 {
        schema_version: 1,
        decision_uid: input.decision_uid.clone(),
        task_uid: task.task_uid.clone(),
        task_intent_uid: input.root_uid.clone(),
        task_intent_cycle_uid: Some(input.cycle_uid.clone()),
        feature_uid: task.feature_uid.clone(),
        task_spec_sha256: task.task_spec_sha256.clone().unwrap(),
        approved_plan_sha256: task.approved_plan_sha256.clone(),
        source_message_id: input.source_message_id.clone(),
        source_context_sha256: input.source_context_sha256.clone(),
        source: TaskDecisionSourceV1::ExplicitImplementationDirection,
        authority: GateActor::User,
        authorization_receipt: TaskDecisionAuthorityReceiptV1 {
            schema_version: 1,
            receipt_uid: id(),
            task_uid: task.task_uid.clone(),
            task_intent_uid: input.root_uid.clone(),
            feature_uid: task.feature_uid.clone(),
            task_spec_sha256: task.task_spec_sha256.clone().unwrap(),
            approved_plan_sha256: task.approved_plan_sha256.clone(),
            source_context_sha256: input.source_context_sha256.clone(),
            source_message_id: input.source_message_id.clone(),
            subject_sha256: direction_sha256.to_owned(),
            recorded_at_unix_ms: input.generation * 10,
        },
        affected_requirement_ids: Vec::new(),
        created_at_unix_ms: input.generation * 10,
        created_revision: input.generation,
        status: TaskDecisionStatusV1::Active,
        text: input.text.clone(),
    }
}

fn sha256(text: &str) -> String {
    use sha2::Digest as _;
    format!("{:x}", sha2::Sha256::digest(text.as_bytes()))
}

fn grant(
    task_uid: &str,
    decision_uid: &str,
    source_message_id: &str,
    source_context_sha256: &str,
    direction_sha256: &str,
    generation: u64,
) -> ConsolidatedRepairAuthorizationV1 {
    ConsolidatedRepairAuthorizationV1 {
        task_uid: task_uid.to_owned(),
        approved_plan_sha256: "c".repeat(64),
        source_message_id: source_message_id.to_owned(),
        source_context_sha256: source_context_sha256.to_owned(),
        direction_decision_uid: decision_uid.to_owned(),
        direction_revision: generation,
        direction_created_at_unix_ms: generation * 10,
        direction_sha256: direction_sha256.to_owned(),
        review_receipt_uid: id(),
        review_subject_sha256: "d".repeat(64),
        review_diff_sha256: "e".repeat(64),
        reviewed_head_sha: "1".repeat(40),
        blocking_finding_ids: vec!["synthetic-finding".into()],
        authorized_at_revision: generation + 3,
        consumed: true,
        prior_review_bindings: Vec::new(),
        corrective_plan: None,
    }
}

fn task() -> TaskRecord {
    TaskRecord {
        schema_version: 1,
        task_uid: id(),
        feature_uid: id(),
        planning_item_uid: Some(id()),
        task_spec_sha256: Some("a".repeat(64)),
        parent_task_uid: None,
        subtask_uids: Vec::new(),
        dependency_task_uids: Vec::new(),
        approved_requirement_ids: Vec::new(),
        phase: TaskPhase::Repairing,
        revision: 1,
        approved_plan_sha256: "c".repeat(64),
        implementation_sha256: None,
        reviewed_code_head_sha: None,
        reviewed_code_subject_sha256: None,
        code_review: None,
        review_history: Vec::new(),
        repair_attempts: 3,
        consolidated_repair: None,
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
    }
}
