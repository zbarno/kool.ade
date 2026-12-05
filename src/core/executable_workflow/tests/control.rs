use super::*;
use crate::core::executable_workflow::{
    ExecutionView, NodeStatus, ObservedEvent, RunControl, Transition,
};
use uuid::Uuid;

#[test]
fn suspended_run_preserves_in_flight_observations_and_cancel_fences_resume() {
    let graph = parse(&serde_json::from_slice(COMPILED).unwrap()).unwrap();
    let execution = Uuid::new_v4();
    let project = |events: &[Transition]| {
        let history = events
            .iter()
            .enumerate()
            .map(|(index, transition)| ObservedEvent {
                schema_version: 1,
                execution,
                graph_digest: graph.digest().into(),
                sequence: index as u64 + 1,
                observed_at: chrono::Utc::now(),
                transition: transition.clone(),
            })
            .collect::<Vec<_>>();
        ExecutionView::replay(&graph, execution, &history)
    };
    use Transition::*;
    let mut events = vec![
        Activated,
        Started {
            node: "discover".into(),
        },
        Paused,
    ];
    for event in [Resumed, Cancelled { generation: 1 }] {
        let mut next = events.clone();
        next.push(event);
        assert!(project(&next).is_ok());
    }
    events.push(Cancelled { generation: 1 });
    events.push(Succeeded {
        node: "discover".into(),
    });
    let cancelled = project(&events).unwrap();
    assert_eq!(cancelled.control, RunControl::Cancelled { generation: 1 });
    assert_eq!(cancelled.nodes["discover"], NodeStatus::Succeeded);
    for event in [
        Resumed,
        Paused,
        Cancelled { generation: 2 },
        Traversed {
            edge: "discover.approve".into(),
        },
    ] {
        let mut next = events.clone();
        next.push(event);
        assert!(project(&next).is_err());
    }
    let mut paused = vec![Activated, Paused];
    paused.push(Started {
        node: "discover".into(),
    });
    assert!(project(&paused).is_err());
    paused.insert(2, Resumed);
    assert!(project(&paused).is_ok());
}
