use crate::{
    artifacts::planning_store::PlanningStore,
    core::{
        implementation::{self, Implementation},
        lifecycle::{LifecycleStore, TaskRecord},
        planning_work,
    },
};
use std::path::Path;

pub(super) fn assert_dispatch_authorized(
    store: &PlanningStore,
    state_dir: &Path,
    original_task: &TaskRecord,
) {
    let task = LifecycleStore::new(store)
        .task_for_planning_item(original_task.planning_item_uid.as_deref().unwrap())
        .unwrap()
        .unwrap();
    assert!(task.consolidated_repair.as_ref().unwrap().consumed);

    let work = planning_work::load(store).unwrap();
    let authorization = task.consolidated_repair.as_ref().unwrap();
    let owner = work
        .iter()
        .find(|item| {
            item.task_decisions
                .iter()
                .any(|decision| decision.decision_uid == authorization.direction_decision_uid)
        })
        .expect("persisted direction must have a planning-work owner");
    let task_spec_sha256 = task.task_spec_sha256.as_deref().unwrap();
    let directions = planning_work::task_decision_bundle(
        &owner.task_decisions,
        &task.task_uid,
        &owner.uid,
        owner.task_intent_cycle_uid.as_deref(),
        &task.feature_uid,
        task_spec_sha256,
        &task.approved_plan_sha256,
    )
    .unwrap()
    .unwrap();
    let state = implementation::read_state_file(&state_dir.join("state.json")).unwrap();

    assert!(authorized(store, &task, &state, &directions));

    let mut changed_reason = state.clone();
    changed_reason
        .manager_repair_context
        .as_mut()
        .unwrap()
        .manager_reason
        .push_str(" tampered");
    assert!(!authorized(store, &task, &changed_reason, &directions));

    let mut changed_finding_record = state.clone();
    changed_finding_record
        .manager_repair_context
        .as_mut()
        .unwrap()
        .finding_record
        .push_str(" tampered");
    assert!(!authorized(
        store,
        &task,
        &changed_finding_record,
        &directions
    ));

    let mut changed_second_finding = state;
    changed_second_finding
        .manager_repair_context
        .as_mut()
        .unwrap()
        .code_review_findings
        .first_mut()
        .expect("claimed repair must include a second finding")
        .finding_record
        .push_str(" tampered");
    assert!(!authorized(
        store,
        &task,
        &changed_second_finding,
        &directions
    ));
}

fn authorized(
    store: &PlanningStore,
    task: &TaskRecord,
    state: &Implementation,
    directions: &planning_work::ValidatedTaskDirections,
) -> bool {
    implementation::consolidated_repair_dispatch_authorized_for_test(
        store,
        task,
        state,
        Some(&directions.latest_decision_uid),
        Some(&directions.latest_direction),
    )
    .unwrap()
}
