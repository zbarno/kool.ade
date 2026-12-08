use super::setup;

#[test]
fn readiness_action_requires_the_current_feature_snapshot() {
    let (app, _, feature) = setup();
    let crate::app::root::Screen::Connected(project) = &app.screen else {
        panic!("fixture must be connected")
    };
    let identity = crate::domain::ArtifactIdentity::from_markdown(&feature)
        .unwrap()
        .unwrap();
    let snapshot = crate::core::lifecycle::plan_snapshot::from_feature_with_author(
        &project.state.planning_store,
        "CHG-997",
        &identity,
        &feature,
        &crate::core::workflow::feature_contract(&feature),
    )
    .unwrap();

    assert_eq!(
        crate::app::root::clarification::readiness_target(
            project.as_ref(),
            &identity.uid,
            &snapshot.content_hash,
        )
        .unwrap(),
        (identity.uid.clone(), 4)
    );
    assert!(
        crate::app::root::clarification::readiness_target(
            project.as_ref(),
            &identity.uid,
            "stale-snapshot",
        )
        .unwrap_err()
        .contains("plan changed")
    );
}
