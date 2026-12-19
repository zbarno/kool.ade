use super::*;
use crate::artifacts::planning_store::StoreMode;

pub(crate) struct PreparedCorrectiveAdoption {
    pub(crate) running_task: TaskRecord,
    pub(crate) prior_decision: planning_work::TaskDecisionRecordV1,
    pub(crate) prior_direction: planning_work::TaskDecisionRecordV1,
}

pub(crate) fn prepare_corrective_adoption(
    store: &PlanningStore,
    task_spec_sha256: &str,
    approved_plan_sha256: &str,
    planning_item_uid: &str,
    intent_uid: &str,
    raw_instructions: &[String],
) -> PreparedCorrectiveAdoption {
    let lifecycle = LifecycleStore::new(store);
    let mut task = repair_attempt_ceiling_task(exhausted_task_for_adoption(
        task_spec_sha256,
        approved_plan_sha256,
        planning_item_uid,
    ));
    let task_uid = task.task_uid.clone();
    let planning_item_uid = task.planning_item_uid.clone().unwrap();
    let feature_uid = task.feature_uid.clone();
    assert_distinct(
        &[&task_uid, &planning_item_uid, &feature_uid, intent_uid],
        "TASK-777",
    );

    let mut owner = Work::new(
        "TASK-777".into(),
        "Synthetic bounded recovery task".into(),
        "Preserve the approved synthetic behavior".into(),
        "Synthetic TaskIntent owner for corrective adoption".into(),
    );
    owner.uid = intent_uid.into();
    owner.feature_uid = Some(feature_uid.clone());
    planning_work::save(store, &[owner]).unwrap();
    let owner = planning_work::load(store)
        .unwrap()
        .into_iter()
        .find(|work| work.uid == intent_uid)
        .unwrap();
    let prior_decision = bind_prior_decision(&mut task, &owner);
    planning_work::save_task_decision(store, intent_uid, prior_decision.clone()).unwrap();

    let snapshot_path = format!("state/lifecycle_tasks/{task_uid}.json");
    let encoded_snapshot = serde_json::to_vec(&serde_json::json!({
        "uid": task_uid,
        "schemaVersion": 1,
        "createdAtMs": 1,
        "updatedAtMs": 1,
        "revision": task.revision,
        "record": task,
    }))
    .unwrap();
    let store_revision = store.revision().unwrap();
    store
        .transaction_with_revision(&[(snapshot_path, encoded_snapshot)], Some(&store_revision))
        .unwrap();

    let owner = planning_work::load(store)
        .unwrap()
        .into_iter()
        .find(|work| work.uid == intent_uid)
        .unwrap();
    let decision_text =
        crate::core::lifecycle::CorrectivePlanItemV1::direction_text(raw_instructions).unwrap();
    let decision_uid = id();
    let source_message_id = id();
    let source_context = format!(
        "Synthetic corrective adoption for task {task_uid}; rejected receipt {}",
        task.code_review.as_ref().unwrap().receipt_uid
    );
    let source_context_sha256 = hash(source_context.as_bytes());
    let latest_authorization_time = task
        .review_history
        .iter()
        .map(|review| review.recorded_at_unix_ms)
        .chain(std::iter::once(
            task.consolidated_repair
                .as_ref()
                .unwrap()
                .direction_created_at_unix_ms,
        ))
        .max()
        .unwrap();
    let created_at_unix_ms = chrono::Utc::now()
        .timestamp_millis()
        .max(latest_authorization_time.saturating_add(1) as i64)
        as u64;
    let direction = decision_from_parts(
        &task,
        &owner,
        decision_uid.clone(),
        (source_message_id.clone(), source_context_sha256.clone()),
        &decision_text,
        created_at_unix_ms,
        planning_work::TaskDecisionStatusV1::Active,
    );
    let prior_direction = direction.clone();
    let (authorization, plan) = proposal(&task, &direction);
    assert!(task.can_adopt_corrective_plan(&authorization, &plan));
    let event_uid = id();
    let stale = lifecycle.adopt_corrective_plan(
        &task_uid,
        task.revision - 1,
        &event_uid,
        direction.clone(),
        Box::new(crate::core::lifecycle::TaskEvent::CorrectivePlanAdopted {
            authorization: Box::new(authorization.clone()),
            plan: Box::new(plan.clone()),
        }),
    );
    assert!(stale.is_err());
    assert_eq!(lifecycle.load_task(&task_uid).unwrap(), task);
    assert_eq!(
        planning_work::load(store)
            .unwrap()
            .into_iter()
            .find(|work| work.uid == intent_uid)
            .unwrap()
            .task_decisions
            .len(),
        1
    );

    let adopted = lifecycle
        .adopt_corrective_plan(
            &task_uid,
            task.revision,
            &event_uid,
            direction.clone(),
            Box::new(crate::core::lifecycle::TaskEvent::CorrectivePlanAdopted {
                authorization: Box::new(authorization.clone()),
                plan: Box::new(plan.clone()),
            }),
        )
        .unwrap();
    let reopened_store = PlanningStore::new(
        store.project_id,
        store.root.clone(),
        StoreMode::ManagedLocal,
    );
    let reopened = LifecycleStore::new(&reopened_store);
    let persisted = reopened.load_task(&task_uid).unwrap();
    let persisted_owner = planning_work::load(&reopened_store)
        .unwrap()
        .into_iter()
        .find(|work| work.uid == intent_uid)
        .unwrap();
    assert_eq!(
        reopened
            .task_for_planning_item(&planning_item_uid)
            .unwrap()
            .unwrap()
            .task_uid,
        task_uid
    );
    assert_eq!(persisted, adopted);
    assert_eq!(persisted.review_history.len(), 12);
    assert_eq!(persisted.repair_attempts, 10);
    assert_eq!(persisted.corrective_plan.as_ref().unwrap(), &plan);
    assert_eq!(
        persisted.consolidated_repair.as_ref().unwrap(),
        &authorization
    );
    assert_eq!(
        persisted_owner
            .task_decisions
            .iter()
            .filter(|saved| saved.status == planning_work::TaskDecisionStatusV1::Active)
            .count(),
        2
    );
    assert_eq!(
        persisted_owner
            .task_decisions
            .iter()
            .filter(|saved| saved.decision_uid == decision_uid)
            .count(),
        1
    );
    assert_eq!(
        persisted_owner
            .task_decisions
            .iter()
            .find(|saved| saved.decision_uid == prior_decision.decision_uid),
        Some(&prior_decision)
    );
    assert!(persisted.can_dispatch_consolidated_repair(
        &plan.rejected_subject_sha256,
        &plan.rejected_head_sha,
        false,
    ));
    assert!(
        reopened
            .adopt_corrective_plan(
                &task_uid,
                persisted.revision,
                &event_uid,
                direction,
                Box::new(crate::core::lifecycle::TaskEvent::CorrectivePlanAdopted {
                    authorization: Box::new(authorization.clone()),
                    plan: Box::new(plan.clone()),
                }),
            )
            .is_err()
    );
    assert_eq!(reopened.load_task(&task_uid).unwrap(), persisted);

    let claim_event_uid = id();
    let claimed = reopened
        .apply_task_event(
            &task_uid,
            persisted.revision,
            &claim_event_uid,
            crate::core::lifecycle::TaskEvent::ConsolidatedRepairDispatchClaimed {
                review_subject_sha256: plan.rejected_subject_sha256.clone(),
                reviewed_head_sha: plan.rejected_head_sha.clone(),
                blocking_finding_ids: plan.blocking_finding_ids.clone(),
            },
        )
        .unwrap();
    assert_eq!(claimed.revision, persisted.revision + 1);
    assert_eq!(claimed.review_history.len(), 12);
    assert!(claimed.can_begin_consolidated_repair());
    let claimed_store = PlanningStore::new(
        store.project_id,
        store.root.clone(),
        StoreMode::ManagedLocal,
    );
    let claimed_lifecycle = LifecycleStore::new(&claimed_store);
    let durable_claim = claimed_lifecycle.load_task(&task_uid).unwrap();
    assert_eq!(durable_claim, claimed);
    assert!(durable_claim.consolidated_repair.as_ref().unwrap().consumed);
    assert!(
        claimed_lifecycle
            .apply_task_event(
                &task_uid,
                durable_claim.revision,
                &id(),
                crate::core::lifecycle::TaskEvent::ConsolidatedRepairDispatchClaimed {
                    review_subject_sha256: plan.rejected_subject_sha256.clone(),
                    reviewed_head_sha: plan.rejected_head_sha.clone(),
                    blocking_finding_ids: plan.blocking_finding_ids.clone(),
                },
            )
            .is_err()
    );
    assert_eq!(
        claimed_lifecycle.load_task(&task_uid).unwrap(),
        durable_claim
    );

    let running_task = claimed_lifecycle
        .apply_task_event(
            &task_uid,
            claimed.revision,
            &id(),
            crate::core::lifecycle::TaskEvent::BeginConsolidatedRepair,
        )
        .unwrap();
    assert_eq!(running_task.repair_attempts, 11);
    assert_eq!(running_task.review_history.len(), 12);
    assert!(running_task.consolidated_repair.as_ref().unwrap().consumed);
    assert!(running_task.corrective_plan.is_some());
    assert!(running_task.validate().is_ok());

    PreparedCorrectiveAdoption {
        running_task,
        prior_decision,
        prior_direction,
    }
}
