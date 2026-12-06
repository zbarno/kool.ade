// Exercise the native command, configured synthesis harness and local approval store on the
// tracked aggregate request. The provider is scripted; the bytes it receives come from the
// actual rootless Build. No external provider or hosted publication is required.
use super::*;
use crate::runtime_qa::{
    QaDriverActionV1, QaHttpMethodV1, QaRunRequestV1, QaScenarioStepV1, QaScenarioV1,
    RuntimeQaStore,
};
use crate::ui::{ApplicationCommand, Surface};

pub(super) fn verify(
    app: &mut KooladeApp,
    assignment: &feature::qa::Assignment,
    request: &QaRunRequestV1,
    exercise_retry: bool,
) -> QaRunRequestV1 {
    let (ticket, qa) = approve(app, assignment, request);
    if !exercise_retry {
        super::driver::verify(app, assignment, request, &ticket, &qa, false);
        return request.clone();
    }
    super::driver::verify(app, assignment, request, &ticket, &qa, true);
    use crate::runtime_qa::QaOutcome;
    let key = DefinitionKey {
        task_intent: assignment.task,
        phase: SourceFile::Implementation,
        version: std::num::NonZeroU32::MIN,
    };
    let store = match &app.screen {
        Screen::Connected(project) => project.state.planning_store.clone(),
        _ => unreachable!(),
    };
    let journal = WorkflowJournal::open(&store, key, assignment.execution).unwrap();
    let prior = journal.read().unwrap();
    let Transition::RuntimeQaReported {
        node,
        request: original_ref,
        outcome: QaOutcome::InfrastructureBlocked,
        ..
    } = &prior.last().unwrap().transition
    else {
        panic!("first report was not durable")
    };
    *app = board_tests::restart_fixture(std::mem::take(app));
    let Screen::Connected(project) = &mut app.screen else {
        unreachable!()
    };
    project.planning_work =
        crate::core::planning_work::load(&project.state.planning_store).unwrap();
    app.retry_workflow_qa(key, assignment.execution).unwrap();
    let history = journal.read().unwrap();
    assert_eq!(history.len(), prior.len() + 1);
    assert_eq!(
        serde_json::to_vec(&history[..prior.len()]).unwrap(),
        serde_json::to_vec(&prior).unwrap(),
    );
    let Transition::RuntimeQaRetryPrepared {
        request: retry_ref, ..
    } = &history.last().unwrap().transition
    else {
        panic!("retry did not preserve the logical QA node")
    };
    assert_eq!(
        feature::qa::recipes::read_request(&store, key, assignment.execution, node, original_ref)
            .unwrap(),
        *request
    );
    let retry =
        feature::qa::recipes::read_request(&store, key, assignment.execution, node, retry_ref)
            .unwrap();
    assert_ne!(retry.qa_run_id, request.qa_run_id);
    assert_ne!(retry.execution_session_id, request.execution_session_id);
    assert_eq!(retry.code_head_sha, request.code_head_sha);
    assert_eq!(retry.workflow_subject, request.workflow_subject);
    assert!(qa.load_gate_receipt(&retry.qa_run_id).is_err());
    let (ticket, qa) = approve(app, assignment, &retry);
    super::driver::verify(app, assignment, &retry, &ticket, &qa, false);
    assert_eq!(
        qa.load_current_run(&request.qa_run_id).unwrap().3.outcome,
        QaOutcome::InfrastructureBlocked
    );
    retry
}

fn approve(
    app: &mut KooladeApp,
    assignment: &feature::qa::Assignment,
    request: &QaRunRequestV1,
) -> (String, RuntimeQaStore) {
    let (reference, view) = app
        .workflow_scenario_proposal(assignment.task, assignment.execution)
        .expect("native scenario actions");
    assert!(view.scenarios.is_empty() && !view.approved);
    let scenario = QaScenarioV1 {
        schema_version: 1,
        id: Uuid::new_v4().to_string(),
        requirement_ids: request.requirement_ids.clone(),
        preconditions: vec![],
        steps: vec![QaScenarioStepV1 {
            driver_action: QaDriverActionV1::ApiRequest {
                method: QaHttpMethodV1::Get,
                path: "/health".into(),
                json_body: None,
                expected_status: 200,
                expected_body_contains: Some("healthy".into()),
            },
            expected_state: Some("health endpoint returned success".into()),
            screenshot_checkpoint: false,
        }],
        expected_results: vec!["health endpoint is ready".into()],
        negative_paths: vec![],
        visual_expectations: vec![],
        redaction_regions: vec![],
        priority: 1,
    };
    let (harness, calls) = crate::app::root::feature_approval::tests::harness(vec![
        serde_json::json!({"scenarios":[scenario]}).to_string(),
    ]);
    app.task_harness = Some(harness);
    app.dispatch(ApplicationCommand::GenerateRuntimeQaScenarios {
        ticket: reference.clone(),
    });
    let Screen::Connected(project) = &mut app.screen else {
        unreachable!()
    };
    let worker = project
        .activity
        .runtime_qa_scenario_synthesis
        .take()
        .expect("scenario synthesis worker");
    let limit = Instant::now() + Duration::from_secs(10);
    let (snapshot, proposal) = loop {
        if let Some(result) = worker.take_result() {
            break result.unwrap();
        }
        assert!(Instant::now() < limit, "scenario synthesis did not return");
        std::thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(&snapshot, request);
    let prompts = calls.lock().unwrap();
    assert_eq!(prompts.len(), 1);
    assert!(
        prompts[0].contains("dist/app.py") && prompts[0].contains(&request.build_artifact_sha256)
    );
    drop(prompts);
    crate::app::root::tick::activity::runtime_qa::persist_synthesized_proposal(
        project, request, &proposal,
    )
    .unwrap();
    let root = RuntimeQaStore::local_root_for_workspace(assignment.project).unwrap();
    let qa = RuntimeQaStore::new(root);
    let (ticket, view) = app
        .workflow_scenario_proposal(assignment.task, assignment.execution)
        .unwrap();
    assert_eq!(view.scenarios.len(), 1);
    let approve = |hash: String| ApplicationCommand::ApproveRuntimeQaScenarios {
        ticket: ticket.clone(),
        expected_task_revision: view.task_revision,
        proposal_sha256: hash,
    };
    app.dispatch(approve("0".repeat(64)));
    assert!(
        qa.load_approved_scenario_proposal(request, view.task_revision)
            .is_err()
    );
    app.dispatch(approve(view.proposal_sha256.unwrap()));
    let approved = qa
        .load_approved_scenario_proposal(request, view.task_revision)
        .unwrap();
    assert_eq!(
        approved.execution_target,
        crate::runtime_qa::QaExecutionTargetV1::IsolatedContainer
    );
    assert!(qa.load_gate_receipt(&request.qa_run_id).is_err());
    (ticket, qa)
}
