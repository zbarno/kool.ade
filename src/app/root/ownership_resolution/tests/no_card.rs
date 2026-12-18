use super::*;

fn normalized_planning_work(project: &crate::app::session::Project) -> Vec<u8> {
    let mut work = crate::core::planning_work::load(&project.state.planning_store).unwrap();
    work.sort_by(|left, right| left.uid.cmp(&right.uid));
    serde_json::to_vec(&work).unwrap()
}

#[test]
fn no_card_dispatch_refuses_active_work_then_preserves_unselected_roots() {
    let mut app = fixture();
    let Screen::Connected(project) = &mut app.screen else {
        panic!("fixture must be connected");
    };
    let feature_uid = uuid::Uuid::new_v4().hyphenated().to_string();
    let canonical = root(&feature_uid, "task:keep", WorkStatus::Todo);
    let canonical_uid = canonical.uid.clone();
    let canonical_key = canonical.key.clone();
    let canonical_cycle_uid = canonical.task_intent_cycle_uid.clone().unwrap();
    let competing = root(&feature_uid, "task:detach", WorkStatus::Todo);
    let competing_uid = competing.uid.clone();
    let competing_cycle_uid = competing.task_intent_cycle_uid.clone().unwrap();
    let untouched = root(&feature_uid, "task:untouched", WorkStatus::Todo);
    let untouched_uid = untouched.uid.clone();
    project.state.active_features = vec![(
        "FEAT-SYNTHETIC".into(),
        active_feature_document(&feature_uid),
    )];
    project.state.active_feature = project.state.active_features.first().cloned();
    project.planning_work = vec![canonical, competing, untouched];
    project.state.baseline_planning_revision = crate::core::planning_work::save_expected(
        &project.state.planning_store,
        &project.planning_work,
        &project.state.baseline_planning_revision,
    )
    .unwrap();
    project.planning_work =
        crate::core::planning_work::load(&project.state.planning_store).unwrap();
    let before = normalized_planning_work(project);
    project.active_planning_work = Some(canonical_key);

    let command = || crate::ui::ApplicationCommand::ResolvePlanOwnership {
        card_uid: None,
        feature_uid: feature_uid.clone(),
        canonical_uid: canonical_uid.clone(),
        canonical_cycle_uid: canonical_cycle_uid.clone(),
        competing_uid: competing_uid.clone(),
        competing_cycle_uid: competing_cycle_uid.clone(),
    };
    app.dispatch_ui_command(command());
    let Screen::Connected(project) = &mut app.screen else {
        unreachable!()
    };
    assert_eq!(
        normalized_planning_work(project),
        before,
        "no-card recovery must refuse while a selected root has active implementation work"
    );
    assert!(
        app.toasts
            .last_message()
            .unwrap()
            .contains("selected task has active planning or implementation work")
    );
    project.active_planning_work = None;
    app.dispatch_ui_command(command());
    let Screen::Connected(project) = &mut app.screen else {
        unreachable!()
    };
    let persisted = crate::core::planning_work::load(&project.state.planning_store).unwrap();
    assert_eq!(
        app.toasts.last_message(),
        Some(
            "Competing task detached from this feature. Its task, cycle, and history remain intact."
        ),
        "second no-card recovery action was refused: {:?}",
        app.toasts.last_message()
    );
    assert!(
        persisted
            .iter()
            .find(|item| item.uid == competing_uid)
            .unwrap()
            .feature_uid
            .is_none()
    );
    assert_eq!(
        persisted
            .iter()
            .find(|item| item.uid == untouched_uid)
            .unwrap()
            .feature_uid
            .as_deref(),
        Some(feature_uid.as_str()),
        "unselected roots must retain their feature ownership"
    );
}

#[test]
fn no_card_dispatch_refuses_durable_lifecycle_ownership() {
    let mut app = fixture();
    let Screen::Connected(project) = &mut app.screen else {
        panic!("fixture must be connected")
    };
    let feature_uid = uuid::Uuid::new_v4().hyphenated().to_string();
    let canonical = root(&feature_uid, "task:keep", WorkStatus::Todo);
    let canonical_uid = canonical.uid.clone();
    let canonical_cycle_uid = canonical.task_intent_cycle_uid.clone().unwrap();
    let competing = root(&feature_uid, "task:detach", WorkStatus::Todo);
    let competing_uid = competing.uid.clone();
    let competing_cycle_uid = competing.task_intent_cycle_uid.clone().unwrap();
    project.state.active_features = vec![(
        "FEAT-SYNTHETIC".into(),
        active_feature_document(&feature_uid),
    )];
    project.state.active_feature = project.state.active_features.first().cloned();
    project.planning_work = vec![canonical, competing];
    project.state.baseline_planning_revision = crate::core::planning_work::save_expected(
        &project.state.planning_store,
        &project.planning_work,
        &project.state.baseline_planning_revision,
    )
    .unwrap();
    let before = normalized_planning_work(project);
    let task_uid = uuid::Uuid::new_v4().hyphenated().to_string();
    let durable_task = crate::core::lifecycle::TaskRecord {
        schema_version: 1,
        task_uid: task_uid.clone(),
        feature_uid: feature_uid.clone(),
        planning_item_uid: Some(competing_uid.clone()),
        task_spec_sha256: Some("d".repeat(64)),
        parent_task_uid: None,
        subtask_uids: Vec::new(),
        dependency_task_uids: Vec::new(),
        approved_requirement_ids: Vec::new(),
        phase: crate::core::lifecycle::TaskPhase::Ready,
        revision: 1,
        approved_plan_sha256: "a".repeat(64),
        implementation_sha256: None,
        reviewed_code_head_sha: None,
        reviewed_code_subject_sha256: None,
        code_review: None,
        review_history: Vec::new(),
        repair_attempts: 0,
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
    };
    let record = serde_json::json!({
        "uid": task_uid,
        "schemaVersion": 1,
        "createdAtMs": 1,
        "updatedAtMs": 1,
        "revision": 1,
        "record": durable_task,
    });
    let task_path = format!("state/lifecycle_tasks/{task_uid}.json");
    project
        .state
        .planning_store
        .save_record(&task_path, &record, 0)
        .unwrap();
    project.state.baseline_planning_revision = project.state.planning_store.revision().unwrap();
    assert_eq!(
        crate::core::lifecycle::LifecycleStore::new(&project.state.planning_store)
            .task_for_planning_item(&competing_uid)
            .unwrap()
            .map(|task| task.task_uid),
        Some(task_uid.clone()),
        "the authoritative lifecycle store resolves this selected planning item"
    );

    app.dispatch_ui_command(crate::ui::ApplicationCommand::ResolvePlanOwnership {
        card_uid: None,
        feature_uid,
        canonical_uid,
        canonical_cycle_uid,
        competing_uid,
        competing_cycle_uid,
    });
    let Screen::Connected(project) = &mut app.screen else {
        unreachable!()
    };
    assert_eq!(
        normalized_planning_work(project),
        before,
        "no-card recovery must refuse because the authoritative lifecycle task owns the selected planning item"
    );
    assert!(
        app.toasts
            .last_message()
            .unwrap()
            .contains("has durable review or implementation ownership")
    );
}
