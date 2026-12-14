// The native task controller must run the approved Build/Test/Start against the reviewed
// Git tree. Unit validators cannot prove the worker actually built and probed the service.
// Uses the disposable workflow repository, existing Python fixture and locked rootless
// runtime. Three local container operations run after the parent integration test.
use super::*;
use crate::{
    project_runtime::{AppSurface, RuntimeOperation, RuntimeReceiptState},
    ui::task_detail::{Command, RuntimeRecipeInput},
};
pub(super) fn verify(
    app: &mut KooladeApp,
    scoped: &PlanningStore,
    ticket: &str,
    assignment: &feature::qa::Assignment,
    revision: u64,
    exercise_retry: bool,
) -> crate::runtime_qa::QaRunRequestV1 {
    let python = |args: &str| RuntimeRecipeInput {
        executable_id: "python".to_owned(),
        argv_lines: args.into(),
        allowed_env_keys_lines: String::new(),
        ..Default::default()
    };
    app.dispatch(crate::ui::ApplicationCommand::TaskDetail(
        Command::AddRuntimeTarget {
            ticket: ticket.into(),
            app_surface: AppSurface::HeadlessService,
            project_relative_root: ".".into(),
            fixture_ref: String::new(),
            artifact_paths: "dist/app.py".into(),
            build: python("-B\nbuild.py"),
            test: python("-B\n-m\nunittest\n-q"),
            start: Box::new(python("-B\ndist/app.py")),
            required_dependencies: Vec::new(),
            approval_proof: crate::ui::layout::RuntimeTargetApprovalProof::for_test(),
            readiness_port: "4173".into(),
            readiness_path: "/health".into(),
            expected_manifest_revision: revision,
        },
    ));
    let runtime = ProjectRuntimeStore::new(scoped);
    let manifest = runtime.load_manifest().unwrap().unwrap();
    let target = manifest
        .candidate_targets
        .iter()
        .find(|t| t.target_id.starts_with("user-target-"))
        .expect("saved local target approval");
    app.dispatch(crate::ui::ApplicationCommand::TaskDetail(
        Command::SelectRuntimeTarget {
            ticket: ticket.into(),
            target_id: target.target_id.clone(),
            expected_manifest_revision: manifest.revision,
        },
    ));
    let Screen::Connected(project) = &mut app.screen else {
        unreachable!()
    };
    let limit = Instant::now() + Duration::from_secs(180);
    loop {
        advance(project, &mut app.task_harness);
        let root = project
            .planning_work
            .iter()
            .find(|w| w.uid == assignment.task.to_string())
            .unwrap();
        match &root.planning_workflow.as_ref().unwrap().stage {
            PlanningStage::RuntimeQaArtifactsReady => break,
            PlanningStage::AwaitingRuntimeQa => assert!(
                Instant::now() < limit,
                "recipe worker timeout: {}",
                root.detail
            ),
            stage => panic!("recipe execution stopped at {stage:?}: {}", root.detail),
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let receipts = runtime
        .receipts_for_task(&assignment.task.to_string())
        .unwrap();
    let passed = receipts
        .iter()
        .filter(|r| {
            r.target_id == target.target_id
                && r.source_sha == assignment.head
                && r.state == RuntimeReceiptState::Passed
        })
        .collect::<Vec<_>>();
    assert_eq!(passed.len(), 3);
    for operation in [
        RuntimeOperation::Build,
        RuntimeOperation::Test,
        RuntimeOperation::Start,
    ] {
        assert_eq!(
            passed.iter().filter(|r| r.operation == operation).count(),
            1
        );
    }
    let build = passed
        .iter()
        .find(|r| r.operation == RuntimeOperation::Build)
        .unwrap();
    let start = passed
        .iter()
        .find(|r| r.operation == RuntimeOperation::Start)
        .unwrap();
    assert!(build.artifact_hashes.contains_key("dist/app.py"));
    assert_eq!(build.artifact_hashes, start.artifact_hashes);
    let store = &project.state.planning_store;
    let key = DefinitionKey {
        task_intent: assignment.task,
        phase: SourceFile::Implementation,
        version: std::num::NonZeroU32::MIN,
    };
    let events = WorkflowJournal::open(store, key, assignment.execution)
        .unwrap()
        .read()
        .unwrap();
    let Transition::RuntimeArtifactsVerified { node, digest, .. } =
        &events.last().unwrap().transition
    else {
        panic!("missing runtime artifact verification")
    };
    let detail =
        feature::read_presentation(store, key, assignment.execution, node, digest).unwrap();
    assert!(detail.contains(&start.receipt_id) && detail.contains(&assignment.head));
    let definition = StoredDefinition::load(store, key).unwrap();
    let replay = crate::core::executable_workflow::ExecutionView::replay(
        &definition.graph,
        assignment.execution,
        &events,
    )
    .unwrap();
    assert_eq!(
        replay.nodes[node],
        crate::core::executable_workflow::NodeStatus::Running
    );
    assert_eq!(&replay.artifacts[node]["runtime_artifacts_ref"], digest);
    let request_hash = &replay.artifacts[node]["runtime_request_ref"];
    let request =
        feature::qa::recipes::read_request(store, key, assignment.execution, node, request_hash)
            .unwrap();
    request.require_runnable().unwrap();
    assert_eq!(request.code_head_sha, assignment.head);
    assert_eq!(request.review_subject_sha256, assignment.review_subject);
    assert_eq!(request.approved_spec_hash, assignment.plan);
    assert_eq!(request.complete_diff_hash, assignment.diff_sha256);
    assert_eq!(request.acceptance_criteria, assignment.acceptance_criteria);
    let subject = request.workflow_subject.as_ref().unwrap();
    assert_eq!(&subject.artifact_evidence_sha256, digest);
    assert_eq!(subject.authors, assignment.authors);
    for (run, session) in &subject.authors {
        assert!(!request.reviewer_is_independent(run, &Uuid::new_v4().to_string()));
        assert!(!request.reviewer_is_independent(&Uuid::new_v4().to_string(), session));
    }
    super::scenarios::verify(app, assignment, &request, exercise_retry)
}
