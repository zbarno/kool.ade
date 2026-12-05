use super::*;

/// A native board retry must launch a distinct reviewer on the original confirmation.
/// The store predicate alone cannot verify dispatch or provider identity. This uses
/// two deterministic in-process providers and one temporary Git project.
#[test]
fn retry_invokes_a_fresh_reviewer_on_the_original_confirmation() {
    use crate::core::lifecycle::plan_snapshot::{plan_review_receipt, user_confirmation_receipt};
    let _shield = crate::core::gitops::test_support::shield("native-plan-review-retry");
    let (mut app, root, _) = setup();
    prepare_reviewable_plan(&mut app, &root);
    let (invalid, _) = harness(vec!["incomplete reviewer reply".into()]);
    app.approve_feature_action_with_harness_for_test("CHG-004", invalid);
    finish_review(&mut app);
    let snapshot = readiness::current_snapshot(&app, "CHG-004");
    let Screen::Connected(project) = &app.screen else {
        unreachable!()
    };
    let store = project.state.planning_store.clone();
    let original = plan_review_receipt(&store, &snapshot).unwrap().unwrap();
    let confirmed = user_confirmation_receipt(&store, &snapshot)
        .unwrap()
        .unwrap();
    assert!(
        crate::core::lifecycle::plan_snapshot::review_retry_available(&store, &snapshot).unwrap()
    );
    let observation = Arc::new(Mutex::new(ReviewObservation::default()));
    app.task_harness = Some(Box::new(PlanReviewerHarness(observation.clone())));
    app.approve_feature_from_board("CHG-004");
    finish_review(&mut app);
    let next = plan_review_receipt(&store, &snapshot).unwrap().unwrap();
    assert_eq!(
        next.decision,
        crate::core::lifecycle::GateDecision::Approved
    );
    assert_eq!(
        next.reviewer_run_id,
        observation.lock().unwrap().execution_id
    );
    assert_ne!(original.reviewer_run_id, next.reviewer_run_id);
    assert_ne!(original.reviewer_session_id, next.reviewer_session_id);
    assert_eq!(
        Some(confirmed),
        user_confirmation_receipt(&store, &snapshot).unwrap()
    );
    drop(app);
    std::fs::remove_dir_all(root).unwrap();
}
