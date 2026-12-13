//! Resolved decision scoping for task generation prompts.
use super::*;
#[test]
fn generation_context_includes_only_exact_feature_resolved_outcomes_in_both_phases() {
    let (mut inputs, dir) = inputs_for("resolved_generation_evidence", "unused");
    let contract = realistic_generation_contract();
    install_approved_feature(&mut inputs, &contract);
    let (feature_id, markdown) = inputs.state.active_feature.as_ref().unwrap();
    let feature_uid = crate::domain::ArtifactIdentity::from_markdown(markdown)
        .unwrap()
        .unwrap()
        .uid;
    let mut matching = crate::domain::OpenItem::new(
        "CLR-901".into(),
        crate::domain::Priority::Blocking,
        crate::domain::ItemKind::Question,
        "Product".into(),
        "Which export format is required?".into(),
        "The format affects the generated bundle.".into(),
    );
    matching.status = crate::domain::ItemStatus::Resolved;
    matching.feature_id = Some(feature_id.clone());
    matching.feature_uid = Some(feature_uid.clone());
    matching.evidence = "STALE OPERATIONAL PAUSE: task generation paused before resolution\n\nResolution outcome: The operator selected the portable archive format.".into();
    matching.recommendation = "OLD RECOMMENDATION: use a different format".into();
    inputs.state.resolved_items.push(matching);

    let mut other_feature = inputs.state.resolved_items[0].clone();
    other_feature.id = "CLR-902".into();
    other_feature.feature_uid = Some("unrelated-feature-uid".into());
    other_feature.evidence = "Resolution outcome: unrelated outcome must not leak".into();
    inputs.state.resolved_items.push(other_feature);
    let approved_feature_before = inputs.state.active_feature.clone();
    let approved_workflow_before = inputs.state.workflow.clone();
    assert!(
        inputs
            .state
            .workflow
            .ready(inputs.state.planning_contract())
    );

    for purpose in [
        crate::core::workflow::TurnPurpose::ReviewForGeneration,
        crate::core::workflow::TurnPurpose::GenerateTasks,
    ] {
        let prompt = crate::core::prompt::generation_context(&inputs.state, purpose, None)
            .expect("bounded generation context");
        assert!(prompt.contains("The operator selected the portable archive format."));
        assert!(prompt.contains("already resolved, never current blockers"));
        assert!(!prompt.contains("STALE OPERATIONAL PAUSE"));
        assert!(!prompt.contains("OLD RECOMMENDATION"));
        assert!(!prompt.contains("unrelated outcome must not leak"));
        assert!(!prompt.contains("CLR-902"));
    }
    assert_eq!(inputs.state.active_feature, approved_feature_before);
    assert_eq!(inputs.state.workflow, approved_workflow_before);
    assert!(
        inputs
            .state
            .workflow
            .ready(inputs.state.planning_contract())
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn task_scoped_generation_outcomes_require_exact_intent_and_cycle() {
    let (mut inputs, dir) = inputs_for("scoped_resolved_generation_evidence", "unused");
    let contract = realistic_generation_contract();
    install_approved_feature(&mut inputs, &contract);
    let (feature_id, markdown) = inputs.state.active_feature.as_ref().unwrap();
    let feature_uid = crate::domain::ArtifactIdentity::from_markdown(markdown)
        .unwrap()
        .unwrap()
        .uid;
    let mut item = crate::domain::OpenItem::new(
        "CLR-903".into(),
        crate::domain::Priority::Blocking,
        crate::domain::ItemKind::Question,
        "Product".into(),
        "Which behavior was chosen?".into(),
        "It affects acceptance.".into(),
    );
    item.status = crate::domain::ItemStatus::Resolved;
    item.feature_id = Some(feature_id.clone());
    item.feature_uid = Some(feature_uid);
    item.task_intent_uid = Some("intent-current".into());
    item.task_intent_cycle_uid = Some("cycle-current".into());
    item.evidence = "Prior evidence.\n\nResolution outcome: current-cycle decision".into();
    inputs.state.resolved_items.push(item.clone());
    let mut other_intent = item;
    other_intent.id = "CLR-904".into();
    other_intent.task_intent_uid = Some("intent-other".into());
    other_intent.evidence =
        "Prior evidence.\n\nResolution outcome: unrelated intent decision".into();
    inputs.state.resolved_items.push(other_intent);

    let scope = crate::core::validation::TaskIntentWorkContext {
        root_uid: "intent-current".into(),
        parent_work_uid: "intent-current".into(),
        cycle_uid: Some("cycle-current".into()),
    };
    let current = crate::core::prompt::generation_context(
        &inputs.state,
        crate::core::workflow::TurnPurpose::GenerateTasks,
        Some(&scope),
    )
    .unwrap();
    assert!(current.contains("current-cycle decision"));
    assert!(!current.contains("unrelated intent decision"));

    let old_cycle = crate::core::validation::TaskIntentWorkContext {
        cycle_uid: Some("cycle-old".into()),
        ..scope.clone()
    };
    let stale = crate::core::prompt::generation_context(
        &inputs.state,
        crate::core::workflow::TurnPurpose::GenerateTasks,
        Some(&old_cycle),
    )
    .unwrap();
    assert!(!stale.contains("current-cycle decision"));
    let _ = std::fs::remove_dir_all(dir);
}
