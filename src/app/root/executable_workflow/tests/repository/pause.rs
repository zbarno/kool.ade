use super::*;
use crate::{artifacts::planning_store::PlanningStore, ui::Surface};

/// Pause through the native surface after the provider begins. Replaying a
/// synthetic event list alone cannot verify the worker's stale-slot recovery.
pub(super) fn during_first_draft(
    app: &mut KooladeApp,
    store: &PlanningStore,
    key: DefinitionKey,
    execution: Uuid,
    calls: &Arc<AtomicUsize>,
    plan: &str,
) {
    let release = Arc::new(AtomicBool::new(false));
    app.task_harness = Some(Box::new(Drafter {
        calls: calls.clone(),
        plan: plan.to_owned(),
        release: Some(release.clone()),
    }));
    until(app, |_| calls.load(Ordering::Acquire) == 1);
    let journal = WorkflowJournal::open(store, key, execution).unwrap();
    let before = journal.read().unwrap().len() as u64;
    app.set_workflow_paused(key, execution, before, true)
        .unwrap();
    release.store(true, Ordering::Release);
    until(app, |_| {
        journal.read().unwrap().len() >= before as usize + 2
    });
    let events = journal.read().unwrap();
    assert_eq!(events.len(), before as usize + 2);
    assert!(matches!(
        events[before as usize].transition,
        Transition::Paused
    ));
    assert!(
        matches!(&events.last().unwrap().transition, Transition::ArtifactProduced { node, .. } if node == "generate_spec")
    );
    assert_eq!(calls.load(Ordering::Acquire), 1);
    let Screen::Connected(project) = &mut app.screen else {
        unreachable!()
    };
    let deadline = Instant::now() + Duration::from_secs(25);
    while project.activity.planning_workflow.worker.is_some() {
        project.activity.planning_workflow.next_tick = None;
        advance(project, &mut app.task_harness);
        assert!(Instant::now() < deadline, "paused worker did not settle");
        std::thread::sleep(Duration::from_millis(5));
    }
    // Resume creates a new worker. Supply the fixture provider for that dispatch.
    app.task_harness = Some(Box::new(Drafter {
        calls: calls.clone(),
        plan: plan.to_owned(),
        release: None,
    }));
    app.set_workflow_paused(key, execution, before + 2, false)
        .unwrap();
}
