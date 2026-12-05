use super::*;

/// Exercises the board command, durable cancellation write and active worker
/// signal together. A controller-only test cannot detect a missing board hook
/// or a signal sent before a failed save. Uses a temporary local Git fixture
/// and a waiting thread, without Docker, a provider or network access.
#[test]
fn board_cancellation_signals_the_workflow_after_the_durable_write() {
    let _lock = crate::test_support::lock_process_environment();
    let mut env = crate::test_support::ProcessEnvironmentGuard::new();
    env.set("KOOLADE_EXECUTABLE_WORKFLOW_PILOT", "1");
    let mut app = board_tests::fixture();
    create_feature(&mut app);
    let Screen::Connected(project) = &mut app.screen else {
        panic!()
    };
    let root = project
        .planning_work
        .iter()
        .find(|w| w.planning_workflow.is_some())
        .unwrap();
    let uid = root.uid.clone();
    let key = root.key.clone();
    let binding = root.planning_workflow.clone().unwrap();
    let flag = Arc::new(AtomicBool::new(false));
    let observed = flag.clone();
    let (release, wait) = std::sync::mpsc::channel();
    project.activity.planning_workflow.worker = Some(Worker {
        task: uid.clone(),
        binding,
        cancel: flag.clone(),
        handle: Some(std::thread::spawn(move || {
            wait.recv()?;
            anyhow::ensure!(
                observed.load(Ordering::Acquire),
                "worker missed cancellation"
            );
            Ok(PlanningStage::Finished)
        })),
    });

    let store = project.state.planning_store.clone();
    let revision = std::mem::replace(
        &mut project.state.baseline_planning_revision,
        "stale".into(),
    );
    app.cancel_board_work(&key);
    assert!(!flag.load(Ordering::Acquire));
    let tombstone = crate::persistence::cancelled_work::planning_id(&uid);
    assert!(
        !crate::persistence::cancelled_work::load(&store)
            .unwrap()
            .contains(&tombstone)
    );
    let Screen::Connected(project) = &mut app.screen else {
        panic!()
    };
    project.state.baseline_planning_revision = revision;
    app.cancel_board_work(&key);
    assert!(
        flag.load(Ordering::Acquire),
        "board command must signal before any scheduler tick"
    );
    assert!(
        crate::persistence::cancelled_work::load(&store)
            .unwrap()
            .contains(&tombstone)
    );
    release.send(()).unwrap();
    let Screen::Connected(project) = &mut app.screen else {
        panic!()
    };
    let mut worker = project.activity.planning_workflow.worker.take().unwrap();
    assert_eq!(
        worker.handle.take().unwrap().join().unwrap().unwrap(),
        PlanningStage::Finished
    );
    project.activity.planning_workflow.next_tick = None;
    assert!(scheduling::next(project).is_none());
}
