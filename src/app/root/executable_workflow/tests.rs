use super::*;
use crate::app::root::{KooladeApp, Screen, board_tests};
use crate::core::git_intent::{GitIntentSelectionV1, PublicationModeV1};
use crate::core::planning_work::WorkKind;
use crate::harness::{HarnessOutcome, PlanningRequest};
use std::sync::atomic::AtomicUsize;

struct Author(Arc<AtomicUsize>);
impl AiHarness for Author {
    fn label(&self) -> String {
        "fixture workflow author".into()
    }
    fn check_available(&self) -> Result<String, crate::error::AppError> {
        Ok(self.label())
    }
    fn execute(&self, request: &PlanningRequest) -> Result<HarnessOutcome, crate::error::AppError> {
        assert_eq!(request.mode, crate::harness::ExecutionMode::Manager);
        assert_eq!(
            request.prompt_manifest.as_ref().unwrap().role_version,
            "workflow_author/v1"
        );
        assert!(request.prompt_body.contains("Improve the project outline"));
        assert!(request.prompt_body.contains("w.review_loop(subject="));
        assert!(request.prompt_body.contains("w.repair_loop(subject="));
        assert!(
            request
                .prompt_body
                .contains("pass kind and subject to w.approval")
        );
        assert!(request.prompt_body.contains("as an unassigned statement"));
        assert!(
            request
                .prompt_body
                .contains("workflow = w.build() with no arguments")
        );
        for total in [None, Some(13)] {
            request
                .progress_tx
                .send(crate::harness::LiveProgress {
                    model_calls: vec![crate::harness::ModelCallUsage {
                        call_id: "workflow-author-fixture".into(),
                        provider: Some("fixture-provider".into()),
                        model: Some("fixture-model".into()),
                        input_tokens: Some(8),
                        output_tokens: Some(5),
                        reasoning_tokens: Some(2),
                        total_tokens: total,
                        ..Default::default()
                    }],
                    ..Default::default()
                })
                .unwrap();
        }
        self.0.fetch_add(1, Ordering::SeqCst);
        let source = if request.prompt_body.contains("feature-implementation-v1") {
            assert!(request.prompt_body.contains("approved-plan-1"));
            assert!(request.prompt_body.contains(
                "Use w.activity for both workspace.prepare and implementation.decompose"
            ));
            assert!(request.prompt_body.contains("## Selected Plan"));
            assert!(
                request.prompt_body.contains("acceptanceCriteria")
                    || request.prompt_body.contains("acceptance_criteria")
            );
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/fixtures/executable-workflow/feature-implementation.py"
            ))
        } else if request.prompt_body.contains("feature-planning-v1") {
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/fixtures/executable-workflow/feature-planning.py"
            ))
        } else {
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/fixtures/executable-workflow/planning.py"
            ))
        };
        let source = if request.prompt_body.contains("feature-implementation-v1")
            && std::env::var_os("KOOLADE_TEST_WORKFLOW_HOSTED_CHECKS").is_some()
        {
            let prior = concat!(
                "w.complete(\n",
                "    id=\"implementation_phase_complete\",\n",
                "    depends_on=[publication],\n",
                "    outputs={\"pr_ref\": publication.output(\"pull_request_ref\")},\n",
                ")",
            );
            assert!(source.contains(prior));
            source.replace(prior, r#"checks = w.activity(
    id="observe_hosted_checks",
    capability="github.observe_checks",
    inputs={"pr": publication.output("pull_request_ref")},
    depends_on=[publication],
)

w.complete(
    id="implementation_phase_complete",
    depends_on=[checks],
    outputs={"pr_ref": publication.output("pull_request_ref"), "hosted_checks_ref": checks.output("hosted_checks_ref")},
)"#)
        } else {
            source.to_owned()
        };
        Ok(HarnessOutcome {
            final_text: serde_json::json!({"schema_version":1,
                "source":source
            })
            .to_string(),
            envelope: None,
            stderr_tail: String::new(),
        })
    }
}

#[track_caller]
fn until(app: &mut KooladeApp, stages: impl Fn(&PlanningStage) -> bool) {
    until_with_timeout(app, Duration::from_secs(25), stages);
}

#[track_caller]
fn until_with_timeout(
    app: &mut KooladeApp,
    timeout: Duration,
    stages: impl Fn(&PlanningStage) -> bool,
) {
    let limit = Instant::now() + timeout;
    let Screen::Connected(project) = &mut app.screen else {
        panic!()
    };
    loop {
        project.activity.planning_workflow.next_tick = None;
        advance(project, &mut app.task_harness);
        let work = project
            .planning_work
            .iter()
            .find(|work| work.planning_workflow.is_some())
            .unwrap();
        let stage = &work.planning_workflow.as_ref().unwrap().stage;
        if stages(stage) {
            return;
        }
        assert_ne!(stage, &PlanningStage::NeedsAttention, "{}", work.detail);
        assert!(
            Instant::now() < limit,
            "timed out in {stage:?} after {timeout:?}: {}",
            work.detail
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn create_feature(app: &mut KooladeApp) {
    create_feature_from(app, "main");
}
fn create_feature_from(app: &mut KooladeApp, source: &str) {
    create_work_from(
        app,
        source,
        WorkKind::Feature,
        "Improve the project outline",
    );
}

fn create_work_from(app: &mut KooladeApp, source: &str, kind: WorkKind, goal: &str) {
    app.create_planning_task(
        kind,
        goal,
        None,
        None,
        [(
            "root".into(),
            GitIntentSelectionV1 {
                source_ref: source.into(),
                destination_ref: "main".into(),
                publication_mode: PublicationModeV1::HoldForReview,
            },
        )]
        .into(),
        Default::default(),
    );
}

/// Exercises native creation, app-owned provider routing, the isolated compiler,
/// durable restart, egui approval and terminal replay. A reducer test cannot
/// prove these entry points agree. Uses one fake provider, real local rootless
/// Docker with the locked Python image, a synthetic Git repo, and egui frames.
#[test]
#[ignore = "requires Linux rootless Docker with the locked Python image"]
fn created_feature_runs_discovery_and_restores_the_ui_approval_after_restart() {
    let _env_lock = crate::test_support::lock_process_environment();
    let mut env = crate::test_support::ProcessEnvironmentGuard::new();
    env.set("KOOLADE_EXECUTABLE_WORKFLOW_PILOT", "1");
    let mut app = board_tests::fixture();
    let calls = Arc::new(AtomicUsize::new(0));
    route::wait_before_author_selection(&mut app);
    app.task_harness = Some(Box::new(Author(calls.clone())));
    until(&mut app, |s| matches!(s, PlanningStage::Review { .. }));
    let Screen::Connected(project) = &app.screen else {
        panic!()
    };
    let key = project
        .planning_work
        .iter()
        .find(|w| w.planning_workflow.is_some())
        .unwrap()
        .key
        .clone();
    let mut app = board_tests::restart_fixture(app);
    let Screen::Connected(project) = &mut app.screen else {
        panic!()
    };
    project.planning_work =
        crate::core::planning_work::load(&project.state.planning_store).unwrap();
    let ctx = egui::Context::default();
    ctx.data_mut(|d| d.insert_temp(egui::Id::new("koolade_selected_planning"), key));
    board_tests::frame(&mut app, &ctx, vec![]);
    board_tests::click_text(&mut app, &ctx, "Approve discovery report");
    until(&mut app, |s| *s == PlanningStage::Finished);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let Screen::Connected(project) = &app.screen else {
        panic!()
    };
    let work = project
        .planning_work
        .iter()
        .find(|w| w.planning_workflow.is_some())
        .unwrap();
    let binding = work.planning_workflow.as_ref().unwrap();
    let key = DefinitionKey {
        task_intent: Uuid::parse_str(&work.uid).unwrap(),
        phase: SourceFile::Planning,
        version: std::num::NonZeroU32::MIN,
    };
    let store = &project.state.planning_store;
    let definition = StoredDefinition::load(store, key).unwrap();
    let origin = definition.origin.unwrap();
    assert_eq!(origin.execution, binding.execution);
    assert_eq!(origin.attempt.get(), 1);
    assert_eq!(origin.validator_version, 1);
    let claim = store
        .read(format!(
            "{}/generation/{}/1/invocation.json",
            key.directory(),
            binding.execution
        ))
        .unwrap();
    use sha2::Digest;
    assert_eq!(
        origin.invocation_sha256,
        format!("{:x}", sha2::Sha256::digest(claim))
    );
    let graph = definition.graph;
    let events = crate::core::executable_workflow::WorkflowJournal::open(
        &project.state.planning_store,
        key,
        binding.execution,
    )
    .unwrap()
    .read()
    .unwrap();
    assert!(
        crate::core::executable_workflow::ExecutionView::replay(&graph, binding.execution, &events)
            .unwrap()
            .completed
    );
}

/// Exercises the crash window between the journal append and board save with
/// the native controller and private planning store. No provider or Docker needed.
#[test]
fn recorded_approval_resumes_after_a_stale_board_projection() {
    let (mut app, key, execution, subject) = waiting_discovery();
    let Screen::Connected(project) = &mut app.screen else {
        unreachable!()
    };
    discovery::approve(&project.state.planning_store, key, execution, &subject).unwrap();

    let mut app = board_tests::restart_fixture(app);
    let Screen::Connected(project) = &mut app.screen else {
        unreachable!()
    };
    project.planning_work =
        crate::core::planning_work::load(&project.state.planning_store).unwrap();
    until(&mut app, |s| *s == PlanningStage::Finished);
}

mod repository;

fn waiting_discovery() -> (KooladeApp, DefinitionKey, Uuid, String) {
    use crate::core::{executable_workflow::PlanningBinding, planning_work::Work};
    let mut app = board_tests::fixture();
    let Screen::Connected(project) = &mut app.screen else {
        unreachable!()
    };
    let mut work = Work::new(
        "recovery".into(),
        "Discovery".into(),
        "Discover".into(),
        String::new(),
    );
    let key = DefinitionKey {
        task_intent: Uuid::parse_str(&work.uid).unwrap(),
        phase: SourceFile::Planning,
        version: std::num::NonZeroU32::MIN,
    };
    let execution = Uuid::new_v4();
    let store = &project.state.planning_store;
    StoredDefinition::create(
        store,
        key,
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/executable-workflow/planning.py"
        )),
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/executable-workflow/compiled.json"
        )),
    )
    .unwrap();
    let subject = loop {
        match discovery::advance(store, key, execution).unwrap() {
            discovery::DiscoveryProgress::Advanced => continue,
            discovery::DiscoveryProgress::AwaitingReview { subject } => break subject,
            discovery::DiscoveryProgress::Completed => panic!("approval was skipped"),
        }
    };
    work.planning_workflow = Some(PlanningBinding {
        approved_planning_run: None,
        pending_planning_run: None,
        prior_feature_uids: Default::default(),
        implementation_migration: None,
        pending_implementation_migration: None,
        git_intent_revision: None,
        template: crate::core::executable_workflow::PlanningTemplate::Discovery,
        execution,
        stage: PlanningStage::Review {
            subject: subject.clone(),
        },
    });
    project.planning_work.push(work);
    project.save_planning_work().unwrap();
    (app, key, execution, subject)
}

mod cancellation;
mod cancellation_recovery;
mod compatibility;
mod route;
