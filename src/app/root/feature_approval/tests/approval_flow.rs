use super::*;
#[path = "approval_flow/publication_retry.rs"]
mod publication_retry;

#[path = "approval_flow/concurrent_generation.rs"]
mod concurrent_generation;
#[path = "approval_flow/stale_approval.rs"]
mod stale_approval;

#[path = "approval_flow/clarification_continuation.rs"]
mod clarification_continuation;
#[path = "approval_flow/compare.rs"]
mod compare;
#[path = "approval_flow/plan_choice.rs"]
mod plan_choice;
#[path = "approval_flow/request_changes.rs"]
mod request_changes;

#[test]
fn board_approval_dispatches_task_generation_after_required_approvals() {
    // Production boundary: the app tick dispatches task generation after the
    // plan and repository Git intent are explicitly approved. Reducer tests
    // cannot prove the guarded work card reaches the production turn launcher.
    // External dependencies: none. Setup cost: one temporary Git project plus egui frames.
    let _shield = crate::core::gitops::test_support::shield("feature-approval");
    let (mut app, root, review) = setup();
    ensure_test_plan_adopted(&mut app, "CHG-004");
    record_test_plan_author(&mut app, "CHG-004");
    assert!(
        app.task_offer().is_none(),
        "reproduce stale review hiding the old offer"
    );
    let (h, calls) = harness(vec![review.to_string()]);
    app.task_harness = Some(h);
    let ctx = egui::Context::default();
    frame(&mut app, &ctx, vec![]);
    let output = frame(&mut app, &ctx, vec![]);
    assert!(text_position(&output, "CHG-004: Saved searches").is_some());
    click_text(&mut app, &ctx, "Review specification");
    let details = frame(&mut app, &ctx, vec![]);
    assert!(text_position(&details, "Confirm this plan").is_some());
    assert!(text_position(&details, "Request changes").is_some());
    click_text(&mut app, &ctx, "Confirm this plan");
    assert_current_test_plan_confirmation(&mut app, "CHG-004");
    record_test_plan_review_and_merge(
        &mut app,
        "CHG-004",
        crate::core::lifecycle::GateDecision::Approved,
    );
    app.approve_feature_from_board("CHG-004");
    assert!(app.feature_approved("CHG-004"));
    let generation_key = match &app.screen {
        Screen::Connected(project) => project
            .planning_work
            .iter()
            .find(|work| work.kind == crate::core::planning_work::WorkKind::TaskGeneration)
            .map(|work| work.key.clone())
            .expect("approval creates a board task-generation card"),
        _ => panic!("project remains connected"),
    };
    assert!(matches!(&app.screen, Screen::Connected(project) if !project.queue.auto_publish));
    assert!(
        app.task_messages("CLR-026")
            .last()
            .unwrap()
            .text
            .contains("Plan confirmation recorded for CHG-004")
    );
    assert!(matches!(&app.screen, Screen::Connected(project) if project.active_turn.is_none()));
    approve_test_git_intent(&mut app, &generation_key, "CHG-004");
    if let Screen::Connected(project) = &mut app.screen {
        project.activity.pending.clear();
    }
    crate::app::root::tick::activity::advance_for_test(&mut app);
    assert!(
        matches!(&app.screen, Screen::Connected(project) if project.active_turn.is_some()),
        "task generation should start after explicit Git intent approval: {:?}",
        match &app.screen {
            Screen::Connected(project) => project
                .planning_work
                .iter()
                .find(|work| work.key == generation_key)
                .map(|work| work.detail.clone()),
            Screen::Welcome => None,
        }
    );
    let applied = finish(&mut app);
    assert!(applied, "{:?}", app.chat_messages());
    assert!(
        app.feature_approved("CHG-004"),
        "review receipts should survive the preparation turn"
    );
    assert!(calls.lock().unwrap()[0].contains("Do not ask for approval again"));
    let (h, generated) = harness(vec![decomposer_graph(&app)]);
    app.task_harness = Some(h);
    app.continue_feature_generation(applied);
    assert!(finish(&mut app), "{:?}", app.chat_messages());
    assert_eq!(generated.lock().unwrap().len(), 1);
    let Screen::Connected(p) = &app.screen else {
        panic!()
    };
    assert!(has_current_task_batch(p.as_ref()));
    assert!(
        p.task_documents
            .iter()
            .any(|doc| doc.text.contains("Feature ID: CHG-004"))
    );
    assert!(app.feature_actions(Some("CLR-026")).is_empty());
    assert!(app.implementation_offer());
    assert!(matches!(&app.screen, Screen::Connected(project) if !project.queue.auto_publish));
    drop(app);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn done_task_intent_children_keep_the_unmet_plan_gate_visible_on_the_board() {
    // Production boundary: the app's feature-action projection is grouped into
    // the rendered Board alongside its TaskIntent root. A lifecycle reducer
    // cannot prove that a Done root and Done children leave the gate card
    // visible and actionable. Uses a local synthetic Git project and egui;
    // no Docker, network, or model service. Setup cost is moderate.
    let _shield = crate::core::gitops::test_support::shield("done-children-plan-gate");
    let (mut app, root_dir, _) = setup();
    ensure_test_plan_adopted(&mut app, "CHG-004");
    record_test_plan_author(&mut app, "CHG-004");

    let mut root = crate::core::planning_work::Work::new(
        "task:intent-done-gate".into(),
        "Feature: Saved searches".into(),
        "Persist and restore saved searches".into(),
        "Planning records are already Done".into(),
    );
    let root_uid = root.uid.clone();
    let feature_uid = match &app.screen {
        crate::app::root::Screen::Connected(project) => {
            let (_, body) = project
                .state
                .active_features
                .iter()
                .find(|(id, _)| id == "CHG-004")
                .expect("fixture feature remains active");
            crate::domain::ArtifactIdentity::from_markdown(body)
                .unwrap()
                .unwrap()
                .uid
        }
        crate::app::root::Screen::Welcome => panic!("approval fixture remains connected"),
    };
    root.kind = crate::core::planning_work::WorkKind::Feature;
    root.status = crate::core::planning_work::WorkStatus::Done;
    root.task_intent_uid = Some(root_uid.clone());
    root.feature_uid = Some(feature_uid);
    root.feature_id = Some("CHG-004".into());
    let mut children = (0..2)
        .map(|_| {
            let mut child = crate::core::planning_work::Work::new(
                uuid::Uuid::new_v4().hyphenated().to_string(),
                "Resolved planning item".into(),
                "Planning work was marked Done".into(),
                String::new(),
            );
            child.kind = crate::core::planning_work::WorkKind::Question;
            child.status = crate::core::planning_work::WorkStatus::Done;
            child.parent_uid = Some(root_uid.clone());
            child.task_intent_uid = Some(root_uid.clone());
            child
        })
        .collect::<Vec<_>>();

    let crate::app::root::Screen::Connected(project) = &mut app.screen else {
        panic!("approval fixture remains connected");
    };
    project.planning_work = vec![root.clone()];
    project.planning_work.append(&mut children);
    project.save_planning_work().unwrap();

    let board = app.planning_board();
    let projected_root = board
        .planning_work
        .iter()
        .find(|work| work.uid == root_uid)
        .unwrap();
    assert_ne!(
        board.task_intent_lifecycle(projected_root),
        crate::core::task_intent::TaskIntentLifecycle::Complete,
        "Done planning children cannot satisfy the unconfirmed plan gate"
    );
    assert!(
        app.feature_actions(None)
            .iter()
            .any(|action| action.id == "CHG-004" && !action.user_confirmed),
        "the typed plan-confirmation action remains available"
    );

    let context = egui::Context::default();
    let output = frame(&mut app, &context, vec![]);
    assert!(text_position(&output, "Review specification").is_some());
    assert!(text_position(&output, "CHG-004: Saved searches").is_some());
    remove_fixture_root(&root_dir);
}

/// Production boundary: plan review completion persists its task action even
/// when confirmation did not originate from the board. Pure UI tests cannot
/// verify the durable planning-work store. External dependency: local Git;
/// setup cost: one isolated temporary code repository and private local store.
#[test]
fn reviewed_plan_without_board_handler_gets_durable_generation_card() {
    let _shield = crate::core::gitops::test_support::shield("generation-reconcile");
    let (mut app, root, _) = setup();
    let Screen::Connected(project) = &mut app.screen else {
        panic!()
    };
    let status = crate::core::planning_work::WorkStatus::Todo;
    super::super::board::reconcile_task_generation_work(
        project,
        "CHG-004",
        status,
        "Independent review approved.".into(),
    )
    .unwrap();
    super::super::board::reconcile_task_generation_work(
        project,
        "CHG-004",
        status,
        "Independent review approved.".into(),
    )
    .unwrap();
    let generation = project
        .planning_work
        .iter()
        .filter(|work| {
            work.kind == crate::core::planning_work::WorkKind::TaskGeneration
                && work.feature_id.as_deref() == Some("CHG-004")
        })
        .collect::<Vec<_>>();
    assert_eq!(
        generation.len(),
        1,
        "reconciliation must not duplicate the action"
    );
    assert_eq!(generation[0].status, status);
    assert!(!generation[0].key.is_empty());
    drop(app);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn resolved_conversation_has_action_and_failed_review_retains_approval_for_retry() {
    let _shield = crate::core::gitops::test_support::shield("feature-approval-retry");
    let (mut app, root, _) = setup();
    ensure_test_plan_adopted(&mut app, "CHG-004");
    record_test_plan_author(&mut app, "CHG-004");
    let (h, _) = harness(vec!["malformed response".into()]);
    app.task_harness = Some(h);
    let ctx = egui::Context::default();
    frame(&mut app, &ctx, vec![]);
    click_text(&mut app, &ctx, "Review specification");
    click_text(&mut app, &ctx, "Confirm this plan");
    record_test_plan_review_and_merge(
        &mut app,
        "CHG-004",
        crate::core::lifecycle::GateDecision::Approved,
    );
    app.approve_feature_from_board("CHG-004");
    let generation_key = match &app.screen {
        Screen::Connected(project) => project
            .planning_work
            .iter()
            .find(|work| work.kind == crate::core::planning_work::WorkKind::TaskGeneration)
            .map(|work| work.key.clone())
            .expect("approval creates a board task-generation card"),
        _ => panic!("project remains connected"),
    };
    approve_test_git_intent(&mut app, &generation_key, "CHG-004");
    app.start_task_generation(&generation_key, "CHG-004");
    let applied = finish(&mut app);
    assert!(!applied);
    app.continue_feature_generation(applied);
    assert!(app.feature_approved("CHG-004"));
    assert!(app.pending_feature_generation.is_none());
    assert!(app.chat_messages().iter().any(|message| {
        message
            .text
            .contains("this pause status is not itself a blocker")
            && !message.text.contains("Resolve the reported issue")
    }));
    assert!(
        matches!(&app.screen, Screen::Connected(project) if project.planning_work.iter().any(|work| work.key == generation_key && work.status == crate::core::planning_work::WorkStatus::NeedsAttention))
    );
    frame(&mut app, &ctx, vec![]);
    click_text(&mut app, &ctx, "Generate tasks: CHG-004: Saved searches");
    let output = frame(&mut app, &ctx, vec![]);
    assert!(
        text_position(&output, "Generate tasks").is_some(),
        "{:?}",
        output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                _ => None,
            })
            .collect::<Vec<_>>()
    );
    drop(app);
    std::fs::remove_dir_all(root).unwrap();
}
