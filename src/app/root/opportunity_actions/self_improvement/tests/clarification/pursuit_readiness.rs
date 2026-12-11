use super::*;

// Production boundary: exercises persisted Evolve clarification through real app
// Manager and Planner workers; verifies readiness and no clone allocation. Unit
// tests cannot prove that handoff. Dependencies: headless app, temporary store,
// fake `gh`, deterministic harnesses; no external services or Docker. Setup cost:
// moderate.
#[cfg(unix)]
#[test]
fn pursued_product_question_reaches_planner_readiness_before_any_clone_is_allocated() {
    use std::os::unix::fs::PermissionsExt;

    let mut app = crate::app::root::board_tests::fixture();
    let opportunity_uid = {
        let crate::app::root::Screen::Connected(project) = &mut app.screen else {
            panic!("fixture should be connected")
        };
        // Board fixtures include legacy PR states that schedule an unrelated
        // attention explanation and can consume the one-shot test harness.
        // This integration is scoped to Evolve clarification and Planner only.
        project.task_documents.clear();
        project.active_implementations.clear();
        project.implementation_states.clear();
        app_product_proposal(project)
    };
    let opportunity_revision = match &app.screen {
        crate::app::root::Screen::Connected(project) => {
            let (_, revision) =
                crate::core::opportunity::OpportunityStore::new(&project.state.planning_store)
                    .load(&opportunity_uid)
                    .unwrap();
            revision
        }
        crate::app::root::Screen::Welcome => panic!("fixture should remain connected"),
    };
    let temp = tempfile::tempdir().unwrap();
    let gh = temp.path().join("gh");
    std::fs::write(
        &gh,
        "#!/bin/sh\n[ \"$1\" = api ] && [ \"$2\" = user ] || exit 2\nprintf '987654321\\n'\n",
    )
    .unwrap();
    std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o700)).unwrap();
    crate::app::root::self_improvement_test_support::decide_product_pursuit(
        &mut app,
        &opportunity_uid,
        opportunity_revision,
        &gh,
    )
    .expect("authenticated product Pursue creates an Evolve planning run");

    let (feature_id, feature_uid, requirement_id, run_uid, original_run_phase, markdown, question) = {
        let crate::app::root::Screen::Connected(project) = &mut app.screen else {
            panic!("fixture should remain connected")
        };
        let (feature_id, markdown) = project
            .state
            .active_feature
            .as_ref()
            .expect("Pursue activates the draft feature");
        let identity = crate::domain::ArtifactIdentity::from_markdown(markdown)
            .unwrap()
            .expect("Pursue gives the draft a stable identity");
        let feature_id = feature_id.clone();
        let feature_uid = identity.uid.clone();
        let markdown = markdown.clone();
        let snapshot = crate::core::lifecycle::PlanSnapshotV1::from_feature(
            &feature_id,
            &identity,
            &markdown,
            &crate::core::workflow::feature_contract(&markdown),
        )
        .unwrap();
        let requirement_id = snapshot.requirements[0].stable_id.clone();
        let spec_revision =
            crate::app::root::planner_pass::spec_revision(project, &feature_uid).unwrap();
        let question = propose_questions(
            vec![QuestionProposal {
                feature_uid: feature_uid.clone(),
                plan_revision: 1,
                decision_subject: "workspace retention".into(),
                decision_domain: "product behavior".into(),
                origin_requirement_ids: vec![requirement_id.clone()],
                category: QuestionCategory::Data,
                priority: QuestionPriority::Blocking,
                question: "Should each workspace choose its own retention period?".into(),
                reason: "The pursued outcome does not specify how retention is selected.".into(),
                options: vec![
                    QuestionOption {
                        id: "workspace".into(),
                        label: "Each workspace chooses".into(),
                        tradeoffs: "Provides local control and needs clear authorization.".into(),
                    },
                    QuestionOption {
                        id: "global".into(),
                        label: "One global period".into(),
                        tradeoffs: "Applies a single retention choice to all workspaces.".into(),
                    },
                ],
                recommended_option_id: None,
                no_answer_impact: "The retention behavior remains ambiguous.".into(),
                evidence_refs: vec![format!("feature:{feature_uid}")],
                assumption_if_deferred: None,
                depends_on_question_ids: Vec::new(),
            }],
            &[],
        )
        .unwrap()
        .remove(0);
        let questions = QuestionStore::new(&project.state.planning_store);
        questions.save(&question, 0).unwrap();
        questions
            .save_readiness(
                &ReadinessChecklistV1 {
                    feature_uid: feature_uid.clone(),
                    plan_revision: 1,
                    spec_revision: Some(spec_revision),
                    required_requirement_ids: Some(vec![requirement_id.clone()]),
                    assessed_axes: Vec::new(),
                    acceptance_tests: Vec::new(),
                    evidence_refs: vec![format!("feature:{feature_uid}")],
                    unresolved_blocker_ids: vec![question.uid.clone()],
                    blocker_notes: Vec::new(),
                    ready: false,
                    stalled: false,
                    no_progress_count: 0,
                    progress_fingerprint: None,
                    revision: 0,
                },
                0,
            )
            .unwrap();
        let decision =
            crate::core::opportunity::OpportunityStore::new(&project.state.planning_store)
                .decision_for_opportunity(&opportunity_uid)
                .unwrap()
                .expect("Pursue decision is persisted");
        let run_uid = crate::core::self_improvement::SelfImprovementStore::run_uid_for_decision(
            &decision.uid,
        )
        .unwrap();
        let run =
            crate::core::self_improvement::SelfImprovementStore::new(&project.state.planning_store)
                .load(&run_uid)
                .unwrap();
        (
            feature_id,
            feature_uid,
            requirement_id,
            run_uid,
            run.phase,
            markdown,
            question,
        )
    };

    // Question and readiness writes above advance the authoritative store;
    // refresh the app's projection before saving the synthetic Work root.
    let planning = match &app.screen {
        crate::app::root::Screen::Connected(project) => project.state.planning_store.clone(),
        crate::app::root::Screen::Welcome => panic!("fixture should remain connected"),
    };
    crate::app::root::self_improvement_test_support::refresh_planning_state(&mut app, &planning);

    // Planner source selection reads approved intent from the owning Work root.
    {
        let crate::app::root::Screen::Connected(project) = &mut app.screen else {
            panic!("fixture should remain connected")
        };
        if !project.planning_work.iter().any(|work| {
            work.parent_uid.is_none()
                && work.kind.starts_task_intent()
                && work.feature_uid.as_deref() == Some(feature_uid.as_str())
        }) {
            // Pursue intentionally creates a draft feature and Evolve run;
            // ordinary task planning creates the owning Work record later.
            // This synthetic root gives the readiness Planner an assigned
            // repository context without changing that production lifecycle.
            let feature_id = project
                .state
                .active_features
                .iter()
                .find_map(|(id, markdown)| {
                    crate::domain::ArtifactIdentity::from_markdown(markdown)
                        .ok()
                        .flatten()
                        .filter(|identity| identity.uid == feature_uid)
                        .map(|_| id.clone())
                })
                .expect("fixture feature must have a published identifier");
            let mut root = crate::core::planning_work::Work::new(
                "TST-EVOLVE".into(),
                "Synthetic Evolve planning root".into(),
                "Exercise repository-backed Planner readiness".into(),
                String::new(),
            );
            root.feature_id = Some(feature_id);
            root.feature_uid = Some(feature_uid.clone());
            root.task_intent_uid = Some(root.uid.clone());
            project.planning_work.push(root);
        }
        let roots = project
            .planning_work
            .iter_mut()
            .filter(|work| {
                work.parent_uid.is_none()
                    && work.kind.starts_task_intent()
                    && work.feature_uid.as_deref() == Some(feature_uid.as_str())
            })
            .collect::<Vec<_>>();
        assert_eq!(roots.len(), 1, "fixture must provide one owning Work root");
        let output = std::process::Command::new("git")
            .args(["rev-parse", "HEAD"])
            .current_dir(&project.state.repo_root)
            .output()
            .unwrap();
        assert!(output.status.success());
        let source_sha = String::from_utf8(output.stdout).unwrap().trim().to_owned();
        let root = roots.into_iter().next().unwrap();
        let intent = crate::test_support::approved_git_intent("root", "main", &source_sha, "main");
        root.git_intents.insert("root".into(), intent.clone());
        root.git_intent = Some(intent.clone());
        root.source_branch = Some(intent.source_ref.clone());
        root.destination_branch = Some(intent.destination_ref.clone());
        project.save_planning_work().unwrap();
    }

    let updated_feature = markdown.replace(
        "## Decisions and Assumptions",
        "## Decisions and Assumptions\n\n- The user chose workspace-specific retention periods.",
    );
    assert_ne!(updated_feature, markdown);
    let manager_output = serde_json::json!({
        "schema_version": 2,
        "assistant_message": "Recorded the user's workspace retention choice.",
        "change_summary": "Record workspace-specific retention choice",
        "document_updates": [{
            "document_id": format!("feature:{feature_id}"),
            "content": updated_feature.clone(),
        }],
        "open_items_added": [],
        "open_items_updated": [],
        "open_items_resolved": [],
        "next_question_id": null,
    })
    .to_string();
    let planner_output = serde_json::json!({
        "proposedQuestions": [],
        "draftChanges": [],
        "readiness": {
            "ready": true,
            "blockers": [],
            "evidence": [format!("feature:{feature_uid}")],
            "assessedAxes": [
                "Who", "What", "When", "Where", "Why", "How", "OutOfScope",
                "CriticalPath", "SystemBoundaries", "FailureBehavior", "DataOwnership",
                "Authorization", "MeasurableSuccess", "TestCases",
            ],
            "acceptanceTests": [{
                "requirementId": requirement_id,
                "testRef": "tests/self-improvement-lifecycle.rs",
            }]
        }
    })
    .to_string();

    let chat_slug = format!("evolve-clarification-{}", uuid::Uuid::new_v4());
    let chat_root = crate::persistence::project_dir(&chat_slug);
    let manager_requests = Arc::new(Mutex::new(Vec::new()));
    let planner_requests = Arc::new(Mutex::new(Vec::new()));
    let crate::app::root::Screen::Connected(project) = &mut app.screen else {
        panic!("fixture should remain connected")
    };
    project.chat_slug = chat_slug;
    app.task_harness = Some(Box::new(ScriptedEvolveHarness {
        output: manager_output,
        requests: Arc::clone(&manager_requests),
    }));
    app.dispatch_ui_command(crate::ui::ApplicationCommand::AnswerClarification {
        uid: question.uid.clone(),
        expected_revision: question.revision,
        answer: "Each workspace should choose its own retention period.".into(),
        selected_option: Some("workspace".into()),
    });
    wait_for_readiness(
        &mut app,
        &planner_output,
        &planner_requests,
        &manager_requests,
        &feature_id,
        &feature_uid,
        &question.uid,
    );

    let crate::app::root::Screen::Connected(project) = &app.screen else {
        panic!("fixture remains connected")
    };
    assert!(project.state.active_features.iter().any(|(id, body)| {
        id == &feature_id && body.contains("The user chose workspace-specific retention periods.")
    }));
    let questions = QuestionStore::new(&project.state.planning_store);
    let readiness = questions
        .load_readiness(&feature_uid)
        .unwrap()
        .expect("Planner readiness is persisted")
        .0;
    assert_eq!(readiness.plan_revision, 2);
    assert!(readiness.ready);
    assert_eq!(readiness.assessed_axes, MATERIAL_AXES.to_vec());
    let answered_question = questions.load(&question.uid).unwrap().0;
    assert_eq!(
        answered_question.answer_text.as_deref(),
        Some("Each workspace should choose its own retention period.")
    );
    assert_eq!(
        answered_question.selected_option.as_deref(),
        Some("workspace")
    );
    let manager_prompt = manager_requests
        .lock()
        .unwrap()
        .iter()
        .find(|prompt| prompt.contains("Each workspace should choose its own retention period."))
        .cloned()
        .expect("Manager receives the clarification request");
    assert!(manager_prompt.contains("Treat the answer as explicit product intent"));
    assert!(manager_prompt.contains("Each workspace should choose its own retention period."));
    assert!(manager_prompt.contains("Selected workspace: Each workspace chooses"));
    let captured_planner_prompts = planner_requests.lock().unwrap();
    let planner_prompt = captured_planner_prompts
        .iter()
        .find(|prompt| prompt.contains("Selected option: workspace"))
        .cloned()
        .unwrap_or_else(|| {
            panic!(
                "follow-up Planner receives the persisted answer; captured prompts: {captured_planner_prompts:#?}"
            )
        });
    assert!(planner_prompt.contains("The user chose workspace-specific retention periods."));
    assert!(planner_prompt.contains("Each workspace should choose its own retention period."));
    assert!(planner_prompt.contains("Selected option: workspace"));
    let run =
        crate::core::self_improvement::SelfImprovementStore::new(&project.state.planning_store)
            .load(&run_uid)
            .unwrap();
    assert_eq!(run.phase, original_run_phase);
    assert!(run.clone_uid.is_none());
    assert!(run.plan_approval_hash.is_none());
    assert!(run.independent_plan_review_uid.is_none());
    assert!(project.active_implementations.is_empty());
    let _ = std::fs::remove_dir_all(chat_root);
}
