use super::*;
use crate::core::executable_workflow::{Transition, WorkflowJournal};
use crate::ui::Surface;

/// Crosses a saved board cancellation, process restart, scheduler recovery,
/// and stale native Resume. Replay alone cannot prove these stores reconcile.
/// Uses one temporary local project and a precompiled fixture without Docker.
#[test]
fn cancelled_board_recovers_one_terminal_event_after_restart() {
    let (mut app, key, execution, _) = waiting_discovery();
    let Screen::Connected(project) = &app.screen else {
        unreachable!()
    };
    let store = project.state.planning_store.clone();
    let journal = WorkflowJournal::open(&store, key, execution).unwrap();
    let before = journal.read().unwrap();
    let last = before.last().unwrap().sequence;
    app.set_workflow_paused(key, execution, last, true).unwrap();
    let tombstone = crate::persistence::cancelled_work::planning_id(&key.task_intent.to_string());
    crate::persistence::cancelled_work::save_expected(
        &store,
        &std::collections::BTreeSet::from([tombstone]),
        &store.revision().unwrap(),
    )
    .unwrap();
    assert!(matches!(
        journal.read().unwrap().last().unwrap().transition,
        Transition::Paused
    ));

    for _ in 0..2 {
        app = board_tests::restart_fixture(app);
        let Screen::Connected(project) = &mut app.screen else {
            unreachable!()
        };
        project.planning_work = crate::core::planning_work::load(&store).unwrap();
        project.cancelled_work = crate::persistence::cancelled_work::load(&store).unwrap();
        assert!(scheduling::next(project).is_none());
        let events = journal.read().unwrap();
        assert_eq!(events.len(), before.len() + 2);
        assert!(matches!(
            events.last().unwrap().transition,
            Transition::Cancelled { generation: 1 }
        ));
        assert!(
            app.set_workflow_paused(key, execution, last + 2, false)
                .is_err()
        );
    }
}
