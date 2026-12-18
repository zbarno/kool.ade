use super::*;

pub(super) type ReviewSnapshot = (String, String, serde_json::Value, serde_json::Value);

pub(super) fn seed_distinct_lifecycle_identity(sandbox: &Sandbox, ticket: &str) {
    let raw = String::from_utf8(sandbox.planning_store.read(ticket).unwrap()).unwrap();
    let planning_item_uid = crate::artifacts::task_docs::parse_metadata(&raw)
        .unwrap()
        .unwrap()
        .uid;
    let old_path = format!("state/lifecycle_tasks/{planning_item_uid}.json");
    let bytes = sandbox.planning_store.read(&old_path).unwrap();
    let mut wrapper: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    let ticket_text = crate::artifacts::task_docs::visible_content(&raw);
    let plan_hash = wrapper["record"]["approved_plan_sha256"]
        .as_str()
        .expect("fixture task has an approved plan hash");
    let spec_hash = format!(
        "{:x}",
        <sha2::Sha256 as sha2::Digest>::digest(
            serde_json::to_vec(&(1_u16, plan_hash, ticket_text.as_str())).unwrap()
        )
    );
    let lifecycle_uid = uuid::Uuid::new_v5(
        &uuid::Uuid::NAMESPACE_URL,
        format!("fixture-lifecycle-task:{planning_item_uid}").as_bytes(),
    )
    .hyphenated()
    .to_string();
    assert_ne!(lifecycle_uid, planning_item_uid);
    wrapper["uid"] = serde_json::Value::String(lifecycle_uid.clone());
    wrapper["record"]["task_uid"] = serde_json::Value::String(lifecycle_uid.clone());
    wrapper["record"]["planning_item_uid"] = serde_json::Value::String(planning_item_uid);
    wrapper["record"]["task_spec_sha256"] = serde_json::Value::String(spec_hash);
    let new_path = format!("state/lifecycle_tasks/{lifecycle_uid}.json");
    sandbox
        .planning_store
        .transaction_with_removals(
            &[(new_path, serde_json::to_vec(&wrapper).unwrap())],
            &[old_path],
            None,
        )
        .unwrap();
}

pub(super) fn review_snapshot(sandbox: &Sandbox, ticket: &str) -> ReviewSnapshot {
    let raw = String::from_utf8(sandbox.planning_store.read(ticket).unwrap()).unwrap();
    let planning_uid = crate::artifacts::task_docs::parse_metadata(&raw)
        .unwrap()
        .unwrap()
        .uid;
    let task = crate::core::lifecycle::LifecycleStore::new(&sandbox.planning_store)
        .task_for_planning_item(&planning_uid)
        .unwrap()
        .expect("lifecycle task maps to the planning item");
    assert_ne!(task.task_uid, task.planning_item_uid.as_deref().unwrap());
    assert_eq!(
        task.planning_item_uid.as_deref(),
        Some(planning_uid.as_str())
    );
    let gate = task
        .code_review
        .as_ref()
        .expect("approved reviewer gate is persisted");
    assert!(gate.reviewer_run_id.is_some());
    assert!(gate.reviewer_session_id.is_some());
    assert!(!task.review_history.is_empty());
    (
        planning_uid,
        task.task_uid,
        serde_json::to_value(gate).unwrap(),
        serde_json::to_value(&task.review_history).unwrap(),
    )
}

pub(super) fn assert_review_preserved(sandbox: &Sandbox, before: ReviewSnapshot) {
    let task = crate::core::lifecycle::LifecycleStore::new(&sandbox.planning_store)
        .task_for_planning_item(&before.0)
        .unwrap()
        .expect("lifecycle task remains mapped after retry");
    assert_eq!(task.task_uid, before.1);
    assert_eq!(
        serde_json::to_value(task.code_review.as_ref()).unwrap(),
        before.2,
        "retry preserves the named reviewer gate"
    );
    assert_eq!(
        serde_json::to_value(&task.review_history).unwrap(),
        before.3,
        "retry preserves the persisted reviewer history"
    );
}
