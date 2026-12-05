use super::*;
use crate::core::lifecycle::{LifecycleStore, PlanSnapshotV1, TaskPhase, test_support};

pub(super) fn wait(
    app: &mut KooladeApp,
    store: &crate::artifacts::planning_store::PlanningStore,
    feature: &str,
) {
    let lifecycle = LifecycleStore::new(store);
    let remaining = lifecycle
        .load_feature(feature)
        .unwrap()
        .task_uids
        .iter()
        .filter(|id| lifecycle.load_task(id).unwrap().phase != TaskPhase::Done)
        .count();
    assert!(remaining > 0);
    let (unused, calls) = native::harness(vec![]);
    app.task_harness = Some(unused);
    until(app, |s| {
        *s == PlanningStage::AwaitingChildCompletion { remaining }
    });
    assert!(calls.lock().unwrap().is_empty());
}

pub(super) fn finish(app: &mut KooladeApp, plan: &PlanSnapshotV1) {
    let Screen::Connected(project) = &mut app.screen else {
        unreachable!()
    };
    let store = project.state.planning_store.clone();
    let lifecycle = LifecycleStore::new(&store);
    let mut tasks: Vec<_> = lifecycle
        .load_feature(&plan.feature_uid)
        .unwrap()
        .task_uids
        .into_iter()
        .map(|id| lifecycle.load_task(&id).unwrap())
        .collect();
    tasks.sort_by_key(|task| task.parent_task_uid.is_none());
    assert!(!tasks.is_empty());
    project.task_documents =
        crate::artifacts::task_docs::load_board(&store, &project.state.workflow);
    for child in tasks {
        let task = lifecycle.load_task(&child.task_uid).unwrap();
        let task = test_support::complete_generated_child_qa(&store, &task, plan);
        assert_eq!(task.phase, TaskPhase::AwaitingSpecReconciliation);
        let (harness, prompts) = native::harness(vec![r#"{"deltas":[]}"#.into()]);
        project.activity.spec_reconciliation = Some(
            crate::app::root::spec_reconciliation::SpecReconciliation::start(
                project, &task, harness,
            )
            .unwrap_or_else(|error| panic!("child {}: {error}", task.task_uid)),
        );
        let limit = Instant::now() + Duration::from_secs(10);
        while project.activity.spec_reconciliation.is_some() {
            crate::app::root::tick::activity::spec_reconciliation::advance_spec_reconciliation(
                project,
                &mut app.task_harness,
            );
            assert!(
                Instant::now() < limit,
                "child reconciliation did not finish"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(prompts.lock().unwrap().len(), 1);
        let finished = lifecycle.load_task(&task.task_uid).unwrap();
        assert_eq!(
            finished.phase,
            TaskPhase::Done,
            "{:?}",
            project.activity.pending
        );
    }
}
