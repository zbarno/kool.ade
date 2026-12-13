use super::*;

#[test]
fn reviewed_ready_feature_reuses_immutable_brief_goal_after_refresh() {
    let root = tempfile::tempdir().unwrap();
    let mut state = crate::core::state::PlannerState::load(root.path()).unwrap();
    state.bootstrap_missing().unwrap();
    let store = state.planning_store.clone();
    let (identity, markdown) = identified(&spec());
    let markdown = crate::domain::ChangeMetadata::write_markdown(
        &markdown,
        &identity,
        crate::domain::ChangeStatus::Ready,
    )
    .unwrap();
    let changes = crate::core::apply::private_document_draft_changes(
        &store,
        &[("feature:CHG-021".into(), markdown.clone())],
    )
    .unwrap();
    store.transaction_with_revision(&changes, None).unwrap();
    let mut workflow = crate::core::workflow::Workflow {
        brief: Some(crate::core::workflow::InterviewBrief {
            feature_name: "Report exports (CHG-021)".into(),
            problem: "Operators need reports".into(),
            goal: "Preserve the operator's original export goal".into(),
            ready_for_tasks: true,
            ..Default::default()
        }),
        reviewed_specification: Some(markdown.clone()),
        ..Default::default()
    };
    crate::artifacts::task_docs::save_workflow(&store, &workflow).unwrap();
    workflow = crate::artifacts::task_docs::load_workflow(&store).unwrap();
    let markdown = crate::core::lifecycle::test_support::approve_and_review_feature(
        &store,
        &mut workflow,
        "CHG-021",
        &markdown,
    )
    .unwrap();
    workflow = crate::artifacts::task_docs::load_workflow(&store).unwrap();
    workflow.brief.as_mut().unwrap().feature_name = "CHG-021".into();
    workflow.brief.as_mut().unwrap().goal = "Untrusted refreshed interview wording".into();
    workflow.brief.as_mut().unwrap().ready_for_tasks = true;
    workflow.reviewed_specification = Some(markdown.clone());
    crate::artifacts::task_docs::save_workflow(&store, &workflow).unwrap();
    let contract = crate::core::workflow::feature_contract(&markdown);
    let snapshot =
        from_feature_with_author(&store, "CHG-021", &identity, &markdown, &contract).unwrap();
    assert_eq!(
        snapshot.original_goal,
        "Preserve the operator's original export goal"
    );
    assert_eq!(snapshot.original_goal_ref, "workflow:brief.goal:CHG-021");

    let lifecycle = crate::core::lifecycle::LifecycleStore::new(&store);
    let feature = lifecycle.load_feature(&identity.uid).unwrap();
    lifecycle
        .apply_feature_event(
            &identity.uid,
            feature.revision,
            &uuid::Uuid::new_v4().hyphenated().to_string(),
            crate::core::lifecycle::FeatureEvent::TaskGraphCreated {
                plan_sha256: feature.approved_plan_sha256.unwrap(),
            },
        )
        .unwrap();
    workflow = crate::artifacts::task_docs::load_workflow(&store).unwrap();
    workflow.brief.as_mut().unwrap().feature_name = "CHG-021".into();
    workflow.brief.as_mut().unwrap().goal = "Untrusted executing refresh".into();
    workflow.brief.as_mut().unwrap().ready_for_tasks = false;
    workflow.reviewed_specification = Some(markdown.clone());
    crate::artifacts::task_docs::save_workflow(&store, &workflow).unwrap();
    let executing_snapshot =
        from_feature_with_author(&store, "CHG-021", &identity, &markdown, &contract).unwrap();
    assert_eq!(
        executing_snapshot.original_goal,
        "Preserve the operator's original export goal"
    );

    workflow = crate::artifacts::task_docs::load_workflow(&store).unwrap();
    workflow.brief.as_mut().unwrap().feature_name = "another feature".into();
    crate::artifacts::task_docs::save_workflow(&store, &workflow).unwrap();
    let mismatched =
        from_feature_with_author(&store, "CHG-021", &identity, &markdown, &contract).unwrap();
    assert_eq!(mismatched.original_goal, "Untrusted executing refresh");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn generation_context_uses_only_exact_persisted_reviewed_snapshot() {
    let root = tempfile::tempdir().unwrap();
    let mut state = crate::core::state::PlannerState::load(root.path()).unwrap();
    state.bootstrap_missing().unwrap();
    let store = state.planning_store.clone();
    let (identity, markdown) = identified(&spec());
    let markdown = crate::domain::ChangeMetadata::write_markdown(
        &markdown,
        &identity,
        crate::domain::ChangeStatus::Ready,
    )
    .unwrap();
    let changes = crate::core::apply::private_document_draft_changes(
        &store,
        &[("feature:CHG-021".into(), markdown.clone())],
    )
    .unwrap();
    store.transaction_with_revision(&changes, None).unwrap();
    let mut workflow = crate::core::workflow::Workflow {
        brief: Some(crate::core::workflow::InterviewBrief {
            feature_name: "CHG-021".into(),
            goal: "Persisted original goal for generation".into(),
            ready_for_tasks: true,
            ..Default::default()
        }),
        reviewed_specification: Some(markdown.clone()),
        ..Default::default()
    };
    crate::artifacts::task_docs::save_workflow(&store, &workflow).unwrap();
    let question = crate::core::planning::QuestionV1 {
        uid: uuid::Uuid::new_v4().hyphenated().to_string(),
        feature_uid: identity.uid.clone(),
        plan_revision: 0,
        decision_subject: "export format".into(),
        decision_domain: "format".into(),
        origin_requirement_ids: vec![],
        category: crate::core::planning::QuestionCategory::Goal,
        priority: crate::core::planning::QuestionPriority::Optional,
        question: "Which export format?".into(),
        reason: "The format determines downstream handling.".into(),
        options: vec![],
        recommended_option_id: None,
        no_answer_impact: "CSV will be used.".into(),
        evidence_refs: vec!["reviewed requirement".into()],
        assumption_if_deferred: None,
        deferred: None,
        depends_on_question_ids: vec![],
        status: crate::core::planning::QuestionStatus::Answered,
        answer_text: Some("Use CSV for this release.".into()),
        evidence_resolution: None,
        selected_option: None,
        answered_by: Some("operator".into()),
        answered_at_ms: Some(1),
        deferred_by: None,
        deferred_at_ms: None,
        revision: 0,
    };
    crate::core::planning::QuestionStore::new(&store)
        .save(&question, 0)
        .unwrap();
    workflow = crate::artifacts::task_docs::load_workflow(&store).unwrap();
    let markdown = crate::core::lifecycle::test_support::approve_and_review_feature(
        &store,
        &mut workflow,
        "CHG-021",
        &markdown,
    )
    .unwrap();
    let lifecycle = crate::core::lifecycle::LifecycleStore::new(&store);
    let feature = lifecycle.load_feature(&identity.uid).unwrap();
    lifecycle
        .apply_feature_event(
            &identity.uid,
            feature.revision,
            &uuid::Uuid::new_v4().hyphenated().to_string(),
            crate::core::lifecycle::FeatureEvent::TaskGraphCreated {
                plan_sha256: feature.approved_plan_sha256.unwrap(),
            },
        )
        .unwrap();
    workflow = crate::artifacts::task_docs::load_workflow(&store).unwrap();
    workflow.brief.as_mut().unwrap().ready_for_tasks = false;
    workflow.reviewed_specification = Some(markdown.clone());
    crate::artifacts::task_docs::save_workflow(&store, &workflow).unwrap();
    let snapshot = from_feature_with_author(
        &store,
        "CHG-021",
        &identity,
        &markdown,
        &crate::core::workflow::feature_contract(&markdown),
    )
    .unwrap();
    assert!(snapshot.decisions.contains("Use CSV for this release."));

    state.active_feature = Some(("CHG-021".into(), markdown.clone()));
    state.active_features = vec![("CHG-021".into(), markdown.clone())];
    let context = crate::core::prompt::generation_context(
        &state,
        crate::core::workflow::TurnPurpose::ReviewForGeneration,
        None,
    )
    .unwrap();
    assert!(context.contains("Persisted original goal for generation"));
    assert!(context.contains("Use CSV for this release."));

    workflow = crate::artifacts::task_docs::load_workflow(&store).unwrap();
    workflow.brief.as_mut().unwrap().feature_name = "CHG-999".into();
    crate::artifacts::task_docs::save_workflow(&store, &workflow).unwrap();
    let mismatched = crate::core::prompt::generation_context(
        &state,
        crate::core::workflow::TurnPurpose::ReviewForGeneration,
        None,
    )
    .unwrap();
    assert!(!mismatched.contains("Persisted original goal for generation"));
    assert!(!mismatched.contains("Use CSV for this release."));
    let _ = std::fs::remove_dir_all(root);
}
