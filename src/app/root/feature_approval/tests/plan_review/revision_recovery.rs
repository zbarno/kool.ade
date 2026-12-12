use super::*;
use crate::app::root::feature_approval::tests::{finish, harness};
use crate::core::lifecycle::plan_snapshot::{
    has_current_user_confirmation, plan_review_receipt, review_observations,
    review_retry_exhausted, user_confirmation_receipt,
};

#[test]
fn exhausted_review_unable_routes_to_feature_revision_without_rewriting_history() {
    let _shield = crate::core::gitops::test_support::shield("review-unable-plan-revision");
    let (mut app, root, _) = setup();
    prepare_reviewable_plan(&mut app, &root);
    let Screen::Connected(project) = &mut app.screen else {
        unreachable!()
    };
    let (_, markdown) = project
        .state
        .active_features
        .iter()
        .find(|(id, _)| id == "CHG-004")
        .unwrap();
    let identity = crate::domain::ArtifactIdentity::from_markdown(markdown)
        .unwrap()
        .unwrap();
    let mut feature_work = crate::core::planning_work::Work::new(
        "feature-work:CHG-004".into(),
        "Plan saved searches".into(),
        "Keep saved searches available after restart.".into(),
        "Feature planning work".into(),
    );
    feature_work.feature_id = Some("CHG-004".into());
    feature_work.feature_uid = Some(identity.uid);
    let work_key = feature_work.key.clone();
    project.planning_work.push(feature_work);
    project.save_planning_work().unwrap();

    let first_snapshot = {
        let Screen::Connected(project) = &app.screen else {
            unreachable!()
        };
        let (_, markdown) = project
            .state
            .active_features
            .iter()
            .find(|(id, _)| id == "CHG-004")
            .unwrap();
        let identity = crate::domain::ArtifactIdentity::from_markdown(markdown)
            .unwrap()
            .unwrap();
        crate::core::lifecycle::plan_snapshot::from_feature_with_author(
            &project.state.planning_store,
            "CHG-004",
            &identity,
            markdown,
            &crate::core::workflow::feature_contract(markdown),
        )
        .unwrap()
    };
    let (invalid, _) = harness(vec!["invalid reviewer output".into()]);
    app.approve_feature_action_with_harness_for_test("CHG-004", invalid);
    finish_review(&mut app);
    let original_receipt;
    let original_confirmation;
    {
        let Screen::Connected(project) = &app.screen else {
            unreachable!()
        };
        original_receipt = plan_review_receipt(&project.state.planning_store, &first_snapshot)
            .unwrap()
            .unwrap();
        original_confirmation =
            user_confirmation_receipt(&project.state.planning_store, &first_snapshot)
                .unwrap()
                .unwrap();
    }
    app.request_feature_changes(
        "CHG-004",
        &first_snapshot.content_hash,
        crate::ui::FeatureChangePurpose::ReviewUnableRecovery,
    );
    assert!(matches!(
        &app.screen,
        Screen::Connected(project)
            if project.active_turn.is_none()
                && review_observations(&project.state.planning_store, &first_snapshot)
                    .unwrap()
                    .len() == 1
    ));
    for _ in 0..2 {
        let (reviewer, _) = harness(vec!["invalid reviewer output".into()]);
        app.task_harness = Some(reviewer);
        app.approve_feature_from_board("CHG-004");
        finish_review(&mut app);
    }

    let (latest_receipt, attempts, old_markdown) = {
        let Screen::Connected(project) = &app.screen else {
            unreachable!()
        };
        assert!(review_retry_exhausted(&project.state.planning_store, &first_snapshot).unwrap());
        assert!(
            !crate::core::lifecycle::plan_snapshot::review_retry_available(
                &project.state.planning_store,
                &first_snapshot
            )
            .unwrap()
        );
        let action = app
            .available_feature_actions(None)
            .into_iter()
            .find(|action| action.id == "CHG-004")
            .expect("exhausted review keeps its action card available");
        assert!(action.review_recovery);
        assert!(!action.retry_review);
        (
            plan_review_receipt(&project.state.planning_store, &first_snapshot)
                .unwrap()
                .unwrap(),
            review_observations(&project.state.planning_store, &first_snapshot).unwrap(),
            project
                .state
                .active_features
                .iter()
                .find(|(id, _)| id == "CHG-004")
                .unwrap()
                .1
                .clone(),
        )
    };
    let updated = old_markdown.replace(
        "Persist saved searches and restore them after restarting.",
        "Persist saved searches across restarts and report when restoration is complete.",
    );
    assert_ne!(updated, old_markdown);
    let reply = serde_json::json!({
        "schema_version": 2,
        "assistant_message": "I clarified the observable restoration result in the feature specification.",
        "document_updates": [{"document_id": "feature:CHG-004", "content": updated, "status": "ready"}],
        "open_items_added": [], "open_items_updated": [], "open_items_resolved": []
    }).to_string();
    let (manager, prompts) = harness(vec![reply]);
    app.task_harness = Some(manager);
    app.request_feature_changes(
        "CHG-004",
        &first_snapshot.content_hash,
        crate::ui::FeatureChangePurpose::ReviewUnableRecovery,
    );
    assert!(matches!(
        &app.screen,
        Screen::Connected(project) if project.active_planning_work.as_deref() == Some(work_key.as_str())
    ));
    assert!(finish(&mut app));
    assert!(prompts.lock().unwrap()[0].contains("KOOLADE_REVIEW_UNABLE_RECOVERY"));
    assert!(
        prompts.lock().unwrap()[0]
            .contains("Do not invent, imply, or convert review limitations into findings")
    );

    let Screen::Connected(project) = &app.screen else {
        unreachable!()
    };
    let (_, revised_markdown) = project
        .state
        .active_features
        .iter()
        .find(|(id, _)| id == "CHG-004")
        .unwrap();
    let revised_identity = crate::domain::ArtifactIdentity::from_markdown(revised_markdown)
        .unwrap()
        .unwrap();
    let revised_snapshot = crate::core::lifecycle::plan_snapshot::from_feature_with_author(
        &project.state.planning_store,
        "CHG-004",
        &revised_identity,
        revised_markdown,
        &crate::core::workflow::feature_contract(revised_markdown),
    )
    .unwrap();
    assert_ne!(revised_snapshot.content_hash, first_snapshot.content_hash);
    assert!(
        !has_current_user_confirmation(&project.state.planning_store, &revised_snapshot).unwrap()
    );
    assert!(
        crate::core::lifecycle::plan_snapshot::current_readiness(
            &project.state.planning_store,
            &revised_snapshot
        )
        .is_err()
    );
    assert_eq!(
        plan_review_receipt(&project.state.planning_store, &first_snapshot)
            .unwrap()
            .unwrap(),
        latest_receipt,
        "latest exhausted review receipt remains unchanged"
    );
    assert_eq!(attempts.len(), 3);
    assert_eq!(
        user_confirmation_receipt(&project.state.planning_store, &first_snapshot).unwrap(),
        Some(original_confirmation),
        "the original confirmation remains unchanged"
    );
    assert_eq!(
        review_observations(&project.state.planning_store, &first_snapshot).unwrap(),
        attempts,
        "all three persisted review attempts remain unchanged"
    );
    assert!(
        attempts.iter().any(|attempt| {
            attempt.receipt == uuid::Uuid::parse_str(&original_receipt.receipt_uid).unwrap()
        }),
        "the first review receipt remains in persisted history"
    );
    drop(app);
    std::fs::remove_dir_all(root).unwrap();
}
