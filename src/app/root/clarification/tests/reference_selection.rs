use super::*;
use sha2::Digest;

#[test]
// Production boundary: the app's real asynchronous Planner authorization route
// must reject a feature-bound durable selection when source/card recovery yields
// no unique task. A storage helper test cannot prove this gate precedes harness
// dispatch. Dependencies: in-process app and temporary planning store; no
// external services. Setup cost: low, using the standard clarification fixture.
fn planner_rejects_feature_selection_without_recoverable_plan_card() {
    let (mut app, question, _) = setup();
    let Screen::Connected(project) = &mut app.screen else {
        panic!("fixture must be connected")
    };
    project
        .planning_work
        .retain(|work| work.feature_uid.as_deref() != Some(question.feature_uid.as_str()));
    let selection = crate::artifacts::reference_selection::SelectedReferenceSnapshot {
        schema_version: 1,
        generation: uuid::Uuid::new_v4(),
        relative_path: "planning/imports/fixture.txt".into(),
        byte_len: 0,
        sha256: format!("{:x}", sha2::Sha256::digest([])),
        binding: crate::artifacts::reference_selection::PlannerReferenceBinding {
            project_id: project.state.planning_store.project_id,
            workspace_id: "unavailable-task-context".into(),
            task_id: "unavailable-task-context".into(),
            feature_uid: question.feature_uid.clone(),
            feature_id: "CHG-997".into(),
            spec_revision: "fixture-revision".into(),
            plan_revision: None,
        },
    };
    let encoded = serde_json::to_vec(&selection).unwrap();
    project
        .state
        .planning_store
        .transaction(
            &[(
                "state/planner-reference_selections/fixture.json".into(),
                encoded,
            )],
            None,
        )
        .unwrap();

    let calls = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let planner =
        crate::app::root::planner_pass::ClarificationPlanner::start_with_reference_support(
            project,
            question.feature_uid,
            question.plan_revision,
            crate::app::root::planner_pass::PassMode::ClarificationContinuation,
            Box::new(CaptureClarificationHarness(calls.clone())),
            false,
        );
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let result = loop {
        if let Some(result) = planner.take_result() {
            break result;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "Planner authorization did not finish"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    };
    assert!(result.unwrap_err().contains("Selected Planner reference"));
    assert!(
        calls.lock().unwrap().is_empty(),
        "the harness must not receive a request"
    );
    drop(app);
}
