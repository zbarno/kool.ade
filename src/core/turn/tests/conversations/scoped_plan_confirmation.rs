use super::*;

#[path = "scoped_plan_confirmation/stale_retry.rs"]
mod stale_retry;

/// Production boundary: a scoped PlanConfirmation must carry its exact linked
/// feature through dispatch, request preparation, and final prompt rendering.
/// A prompt helper test cannot prove those layers preserve the same identity.
/// Uses a temporary local project and scripted harness; low setup cost, no
/// Docker or network.
#[test]
fn scoped_plan_confirmation_renders_its_canonical_feature_once() {
    let (mut inputs, dir) = inputs_for("scoped_plan_confirmation_prompt", "Continue the plan.");
    let feature = crate::domain::ArtifactIdentity::preserve_markdown(
        &format!(
            "# F42: Scoped feature\n\n**Status:** Draft\n\n## Intent\n\nPLAN-CONFIRMATION-CANONICAL-SENTINEL\n{}\n\n## Current Behavior\n\nExisting behavior.\n\n## Desired Behavior\n\nScoped behavior.\n\n## Scope\n\nOnly this feature.\n\n## Affected Product Areas\n\nPlanning.\n\n## Requirements\n\n- Preserve the scoped feature.\n\n## Decisions and Assumptions\n\nNone.\n\n## Acceptance Criteria\n\n- The scoped feature is preserved.\n",
            "x".repeat(20_000)
        ),
        None,
        "F42",
        "Scoped feature",
    )
    .unwrap();
    let identity = crate::domain::ArtifactIdentity::from_markdown(&feature)
        .unwrap()
        .unwrap();
    let feature_uid = identity.uid.clone();
    let feature = crate::domain::ChangeMetadata::write_markdown(
        &feature,
        &identity,
        crate::domain::ChangeStatus::Draft,
    )
    .unwrap();
    let changes = crate::core::apply::private_document_draft_changes(
        &inputs.state.planning_store,
        &[("feature:F42".into(), feature.clone())],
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
        &feature,
        &crate::core::workflow::feature_contract(&feature),
    )
    .unwrap();
    assert!(
        crate::core::task_conversation::canonical_feature_body(
            &inputs.state.planning_store,
            "F42",
            &feature_uid,
            Some("stale-revision"),
            Some(&snapshot.content_hash),
        )
        .is_err()
    );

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
    root.feature_uid = Some(feature_uid.clone());

    let mut confirmation = crate::core::planning_work::Work::new(
        String::new(),
        "Confirm scoped feature plan".into(),
        "Clarify the current plan".into(),
        "Plan confirmation".into(),
    );
    confirmation.key = format!("plan-confirmation:{}", confirmation.uid);
    confirmation.kind = crate::core::planning_work::WorkKind::PlanConfirmation;
    confirmation.status = crate::core::planning_work::WorkStatus::NeedsAttention;
    confirmation.parent_uid = Some(root.uid.clone());
    confirmation.task_intent_uid = Some(root.uid.clone());
    confirmation.feature_id = Some("F42".into());
    confirmation.feature_uid = Some(feature_uid.clone());
    confirmation.plan_confirmation = Some(crate::core::planning_work::PlanConfirmationV1 {
        schema_version: crate::core::planning_work::PLAN_CONFIRMATION_SCHEMA,
        feature_uid,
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
    inputs.state = load_test_state(&dir);
    inputs.state.workflow.brief = Some(crate::core::workflow::InterviewBrief {
        feature_name: "F99: Unrelated workflow feature".into(),
        goal: "UNRELATED-WORKFLOW-BRIEF-SENTINEL".into(),
        ..Default::default()
    });
    inputs.state.active_features = vec![
        ("F42".into(), feature.clone()),
        (
            "F99".into(),
            structured_feature("F99", "Unrelated workflow feature"),
        ),
    ];
    inputs.state.active_feature = Some(("F42".into(), feature));

    struct CapturePrompt(std::sync::mpsc::Sender<String>);
    impl AiHarness for CapturePrompt {
        fn label(&self) -> String {
            "capture-prompt".into()
        }
        fn check_available(&self) -> Result<String, AppError> {
            Ok("test".into())
        }
        fn execute(&self, request: &PlanningRequest) -> Result<HarnessOutcome, AppError> {
            self.0.send(request.prompt_body.clone()).unwrap();
            Ok(HarnessOutcome {
                final_text: "```json\n{\"schema_version\":2,\"assistant_message\":\"Plan context received.\",\"open_items_added\":[],\"open_items_updated\":[],\"open_items_resolved\":[]}\n```".into(),
                envelope: None,
                stderr_tail: String::new(),
            })
        }
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let controller = TurnController::start_scoped(inputs, Box::new(CapturePrompt(tx)), Some(key));
    let rendered = rx
        .recv_timeout(Duration::from_secs(5))
        .unwrap_or_else(|error| {
            panic!(
                "provider prompt was not captured ({error}); outcome: {:?}",
                drain(&controller)
            )
        });
    assert!(rendered.contains("CURRENT CANONICAL LINKED FEATURE"));
    assert!(rendered.contains("PLAN-CONFIRMATION-CANONICAL-SENTINEL"));
    assert!(!rendered.contains("UNRELATED-WORKFLOW-BRIEF-SENTINEL"));
    assert!(rendered.contains(&"x".repeat(20_000)));
    assert_eq!(
        rendered
            .matches("PLAN-CONFIRMATION-CANONICAL-SENTINEL")
            .count(),
        1
    );
    assert!(matches!(drain(&controller), TurnOutcome::Applied { .. }));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn scoped_confirmation_rejects_stale_revision_and_oversized_feature() {
    let (inputs, _) = inputs_for("scoped_confirmation_oversized", "Continue the plan.");
    let canonical_source = |padding: usize| {
        format!(
            "# F42: Scoped feature\n\n**Status:** Draft\n\n## Intent\n\nPLAN-CONFIRMATION-CANONICAL-SENTINEL\n{}\n\n## Current Behavior\n\nExisting behavior.\n\n## Desired Behavior\n\nScoped behavior.\n\n## Scope\n\nOnly this feature.\n\n## Affected Product Areas\n\nPlanning.\n\n## Requirements\n\n- Preserve the scoped feature.\n\n## Decisions and Assumptions\n\nNone.\n\n## Acceptance Criteria\n\n- The scoped feature is preserved.\n",
            "x".repeat(padding)
        )
    };
    let persist_feature = |source: &str, previous: Option<&str>| {
        let markdown = crate::domain::ArtifactIdentity::preserve_markdown(
            source,
            previous,
            "F42",
            "Scoped feature",
        )
        .unwrap();
        let identity = crate::domain::ArtifactIdentity::from_markdown(&markdown)
            .unwrap()
            .unwrap();
        let feature = crate::domain::ChangeMetadata::write_markdown(
            &markdown,
            &identity,
            crate::domain::ChangeStatus::Draft,
        )
        .unwrap();
        let changes = crate::core::apply::private_document_draft_changes(
            &inputs.state.planning_store,
            &[("feature:F42".into(), feature)],
        )
        .unwrap();
        inputs
            .state
            .planning_store
            .transaction(&changes, None)
            .unwrap();
        identity
    };

    let valid_identity = persist_feature(&canonical_source(0), None);
    let valid_body = crate::core::task_conversation::canonical_feature_body(
        &inputs.state.planning_store,
        "F42",
        &valid_identity.uid,
        None,
        None,
    )
    .expect("unbound ordinary path should accept the canonical feature");
    let revision_only = crate::core::task_conversation::canonical_feature_body(
        &inputs.state.planning_store,
        "F42",
        &valid_identity.uid,
        Some("stale-revision"),
        None,
    )
    .expect_err("revision without hash must be rejected");
    assert!(revision_only.contains("requires both confirmed plan revision and content hash"));
    let hash_only = crate::core::task_conversation::canonical_feature_body(
        &inputs.state.planning_store,
        "F42",
        &valid_identity.uid,
        None,
        Some("stale-hash"),
    )
    .expect_err("hash without revision must be rejected");
    assert!(hash_only.contains("requires both confirmed plan revision and content hash"));
    let mismatch = crate::core::task_conversation::canonical_feature_body(
        &inputs.state.planning_store,
        "F42",
        &valid_identity.uid,
        Some("stale-revision"),
        Some("stale-hash"),
    )
    .expect_err("a mismatched complete binding must be rejected");
    assert!(mismatch.contains("no longer matches the confirmed plan revision and content hash"));
    assert!(valid_body.contains("PLAN-CONFIRMATION-CANONICAL-SENTINEL"));

    let oversized_source =
        canonical_source(crate::core::task_conversation::MAX_LINKED_FEATURE_BYTES + 1);
    let identity = persist_feature(&oversized_source, Some(&valid_body));
    assert_eq!(
        identity.uid, valid_identity.uid,
        "fixture update must preserve UID"
    );
    let oversized = crate::core::task_conversation::canonical_feature_body(
        &inputs.state.planning_store,
        "F42",
        &identity.uid,
        None,
        None,
    )
    .expect_err("oversized feature must be rejected");
    assert!(oversized.contains("exceeds the prompt cap"));
}

fn structured_feature(id: &str, title: &str) -> String {
    let identified = crate::domain::ArtifactIdentity::preserve_markdown(
        &format!("# {id}: {title}\n\n## Intent\n\n{title}.\n"),
        None,
        id,
        title,
    )
    .unwrap();
    let identity = crate::domain::ArtifactIdentity::from_markdown(&identified)
        .unwrap()
        .unwrap();
    crate::domain::ChangeMetadata::write_markdown(
        &identified,
        &identity,
        crate::domain::ChangeStatus::Draft,
    )
    .unwrap()
}
