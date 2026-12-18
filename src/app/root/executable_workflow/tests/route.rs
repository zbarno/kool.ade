use super::*;

pub(super) struct Unselected;
impl AiHarness for Unselected {
    fn label(&self) -> String {
        "Unselected".into()
    }
    fn route_blocker(&self) -> Option<String> {
        Some("Choose a coding tool.".into())
    }
    fn check_available(&self) -> Result<String, crate::error::AppError> {
        unreachable!("an unavailable route must not be probed during dispatch")
    }
    fn execute(&self, _: &PlanningRequest) -> Result<HarnessOutcome, crate::error::AppError> {
        unreachable!("an unavailable route must not consume an author attempt")
    }
}

/// The app must persist its route wait before claiming provider work and
/// recover the same assignment after restart. A routing unit test cannot
/// observe task creation, storage, or ordinary reply dispatch. Uses a small
/// temporary Git checkout and local state only; no Docker or network.
#[test]
fn missing_route_preserves_the_workflow_and_reply_draft_across_restart() {
    let _lock = crate::test_support::lock_process_environment();
    let mut env = crate::test_support::ProcessEnvironmentGuard::new();
    env.set("KOOLADE_EXECUTABLE_WORKFLOW_PILOT", "1");
    let mut app = board_tests::fixture();
    app.task_harness = Some(Box::new(Unselected));
    create_feature(&mut app);
    until(&mut app, |s| {
        matches!(s, PlanningStage::AwaitingAuthorRoute { .. })
    });
    let Screen::Connected(project) = &app.screen else {
        panic!()
    };
    let work = project
        .planning_work
        .iter()
        .find(|w| w.planning_workflow.is_some())
        .unwrap();
    let key = work.key.clone();
    let uid = work.uid.clone();
    let binding = work.planning_workflow.clone();
    assert_eq!(work.status, WorkStatus::NeedsAttention);
    let mut app = board_tests::restart_fixture(app);
    let Screen::Connected(project) = &mut app.screen else {
        panic!()
    };
    project.planning_work =
        crate::core::planning_work::load(&project.state.planning_store).unwrap();
    let saved = project.planning_work.iter().find(|w| w.uid == uid).unwrap();
    assert_eq!(saved.planning_workflow, binding);
    assert_eq!(
        binding.as_ref().unwrap().stage.phase(),
        SourceFile::Planning
    );
    assert!(control::dispatch_allowed(&project.state.planning_store, saved).unwrap());
    let definition = DefinitionKey {
        task_intent: Uuid::parse_str(&uid).unwrap(),
        phase: SourceFile::Planning,
        version: std::num::NonZeroU32::MIN,
    };
    assert!(
        !project
            .state
            .planning_store
            .root
            .join(definition.directory())
            .exists()
    );
    project
        .task_chats
        .drafts
        .insert(key.clone(), "Coding tools configured".into());
    app.submit_task_reply(&key);
    let Screen::Connected(project) = &app.screen else {
        panic!()
    };
    assert_eq!(
        project.task_chats.drafts.get(&key).unwrap(),
        "Coding tools configured"
    );
    assert!(!project.task_turns.contains_key(&key));
}

pub(super) fn wait_before_author_selection(app: &mut KooladeApp) {
    app.task_harness = Some(Box::new(Unselected));
    create_feature(app);
    until(app, |s| {
        matches!(s, PlanningStage::AwaitingAuthorRoute { .. })
    });
}
