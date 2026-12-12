use super::*;

/// Production boundary: Retry for a saved PlanConfirmation is rejected after
/// its canonical feature changes, before provider dispatch. A validator test
/// cannot prove the turn controller enforces the binding; this uses a local
/// planning store and scripted harness, with no Docker or network.
#[test]
fn stale_scoped_confirmation_retry_is_rejected_before_provider_dispatch() {
    let (mut inputs, dir) = inputs_for("stale_scoped_confirmation_retry", "Retry the plan review.");
    let source = |intent: &str| {
        format!(
            "# F42: Scoped feature\n\n**Status:** Draft\n\n## Intent\n\n{intent}\n\n## Current Behavior\n\nExisting behavior.\n\n## Desired Behavior\n\nScoped behavior.\n\n## Scope\n\nOnly this feature.\n\n## Affected Product Areas\n\nPlanning.\n\n## Requirements\n\n- Preserve the scoped feature.\n\n## Decisions and Assumptions\n\nNone.\n\n## Acceptance Criteria\n\n- The scoped feature is preserved.\n"
        )
    };
    let initial = crate::domain::ArtifactIdentity::preserve_markdown(
        &source("Original plan."),
        None,
        "F42",
        "Scoped feature",
    )
    .unwrap();
    let identity = crate::domain::ArtifactIdentity::from_markdown(&initial)
        .unwrap()
        .unwrap();
    let initial = crate::domain::ChangeMetadata::write_markdown(
        &initial,
        &identity,
        crate::domain::ChangeStatus::Draft,
    )
    .unwrap();
    let changes = crate::core::apply::private_document_draft_changes(
        &inputs.state.planning_store,
        &[("feature:F42".into(), initial.clone())],
    )
    .unwrap();
    inputs
        .state
        .planning_store
        .transaction(&changes, None)
        .unwrap();
    let snapshot = crate::core::lifecycle::plan_snapshot::from_feature_with_author(
        &inputs.state.planning_store,
        "F42",
        &identity,
        &initial,
        &crate::core::workflow::feature_contract(&initial),
    )
    .unwrap();

    let mut root = crate::core::planning_work::Work::new(
        String::new(),
        "Plan scoped feature".into(),
        "Plan only this feature".into(),
        "Feature planning root".into(),
    );
    root.key = format!("task:{}", root.uid);
    root.kind = crate::core::planning_work::WorkKind::Feature;
    root.task_intent_uid = Some(root.uid.clone());
    root.feature_id = Some("F42".into());
    root.feature_uid = Some(identity.uid.clone());
    let mut confirmation = crate::core::planning_work::Work::new(
        String::new(),
        "Confirm scoped feature plan".into(),
        "Retry the current plan review".into(),
        "Plan confirmation".into(),
    );
    confirmation.key = format!("plan-confirmation:{}", confirmation.uid);
    confirmation.kind = crate::core::planning_work::WorkKind::PlanConfirmation;
    confirmation.status = crate::core::planning_work::WorkStatus::NeedsAttention;
    confirmation.parent_uid = Some(root.uid.clone());
    confirmation.task_intent_uid = Some(root.uid.clone());
    confirmation.feature_id = Some("F42".into());
    confirmation.feature_uid = Some(identity.uid.clone());
    confirmation.plan_confirmation = Some(crate::core::planning_work::PlanConfirmationV1 {
        schema_version: crate::core::planning_work::PLAN_CONFIRMATION_SCHEMA,
        feature_uid: identity.uid.clone(),
        snapshot_content_hash: snapshot.content_hash,
        snapshot_spec_revision: snapshot.spec_revision,
        pin_is_published: false,
        ready: false,
        cause: Some(crate::core::planning_work::PlanNotReadyCause::AssessmentNeeded),
        blockers: vec!["Assess scoped plan".into()],
        evaluation_prompted_for: None,
        interview_refresh: None,
        readiness_refresh: None,
        announced_ready: None,
        evaluated_at_unix_ms: 1,
    });
    let key = confirmation.key.clone();
    crate::core::planning_work::save(&inputs.state.planning_store, &[root, confirmation]).unwrap();

    let revised = crate::domain::ArtifactIdentity::preserve_markdown(
        &source("Updated canonical plan."),
        Some(&initial),
        "F42",
        "Scoped feature",
    )
    .unwrap();
    let revised = crate::domain::ChangeMetadata::write_markdown(
        &revised,
        &identity,
        crate::domain::ChangeStatus::Draft,
    )
    .unwrap();
    let changes = crate::core::apply::private_document_draft_changes(
        &inputs.state.planning_store,
        &[("feature:F42".into(), revised)],
    )
    .unwrap();
    inputs
        .state
        .planning_store
        .transaction(&changes, None)
        .unwrap();
    inputs.state = load_test_state(&dir);

    struct CountDispatch(std::sync::Arc<std::sync::atomic::AtomicUsize>);
    impl AiHarness for CountDispatch {
        fn label(&self) -> String {
            "count-dispatch".into()
        }
        fn check_available(&self) -> Result<String, AppError> {
            Ok("test".into())
        }
        fn execute(&self, _: &PlanningRequest) -> Result<HarnessOutcome, AppError> {
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            panic!("stale scoped retry must not dispatch to the provider")
        }
    }
    let dispatches = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let controller = TurnController::start_scoped(
        inputs,
        Box::new(CountDispatch(dispatches.clone())),
        Some(key),
    );
    match drain(&controller) {
        TurnOutcome::HarnessFailed {
            error: AppError::Other(reason),
            ..
        } => assert_eq!(
            reason,
            "canonical feature F42 no longer matches the confirmed plan revision and content hash"
        ),
        other => panic!("stale scoped retry must report its exact stale reason, got {other:?}"),
    }
    assert_eq!(dispatches.load(std::sync::atomic::Ordering::SeqCst), 0);
    let _ = std::fs::remove_dir_all(dir);
}
