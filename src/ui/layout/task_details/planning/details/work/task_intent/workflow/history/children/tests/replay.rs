use crate::core::executable_workflow::{
    ExecutionView, ObservedEvent, PlannedGraph, SourceFile, Transition, WorkflowSource,
};
use std::time::Instant;
use uuid::Uuid;

pub(super) const GROUP: &str = "implement_children";

/// Measure the reducer that Task Details uses when an observation arrives or the operator seeks.
pub(super) fn measure(count: usize) -> ExecutionView {
    let source = WorkflowSource::new(
        SourceFile::Implementation,
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/executable-workflow/feature-implementation.py"
        )),
    );
    let graph = PlannedGraph::from_compiler(
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/executable-workflow/feature-implementation.json"
        )),
        &source,
    )
    .unwrap();
    use Transition::*;
    let digest = "a".repeat(64);
    let mut transitions = vec![
        Activated,
        Started {
            node: "prepare_workspace".into(),
        },
        WorkspacePrepared {
            node: "prepare_workspace".into(),
            digest: digest.clone(),
        },
        Traversed {
            edge: "prepare_workspace.decompose".into(),
        },
        Started {
            node: "decompose".into(),
        },
        TaskGraphProduced {
            node: "decompose".into(),
            digest: digest.clone(),
        },
        Traversed {
            edge: "decompose.implement_children".into(),
        },
        Started { node: GROUP.into() },
        TaskGroupExpanded {
            node: GROUP.into(),
            digest,
        },
    ];
    for i in 1..=count {
        let task = Uuid::from_u128(i as u128);
        let attempt = Uuid::from_u128(count as u128 + i as u128);
        transitions.push(ChildStarted {
            node: GROUP.into(),
            task,
            attempt,
        });
        transitions.push(ChildFinished {
            node: GROUP.into(),
            task,
            attempt,
            verified_head: Some("a".repeat(40)),
        });
    }
    let execution = Uuid::new_v4();
    let events: Vec<_> = transitions
        .into_iter()
        .enumerate()
        .map(|(i, transition)| ObservedEvent {
            schema_version: 1,
            execution,
            graph_digest: graph.digest().into(),
            sequence: i as u64 + 1,
            observed_at: chrono::Utc::now(),
            transition,
        })
        .collect();
    let replay = |end| ExecutionView::replay(&graph, execution, &events[..end]).unwrap();
    let previous = replay(events.len() - 1);
    assert_eq!(previous.child_attempts.len(), count);
    let start = Instant::now();
    let updated = replay(events.len());
    let update = start.elapsed();
    let start = Instant::now();
    let middle = replay(9 + count);
    let seek = start.elapsed();
    assert!(middle.child_attempts.len() < updated.child_attempts.len());
    eprintln!(
        "nodes={count} event_count={} update_projection_us={} midpoint_seek_us={}",
        events.len(),
        update.as_micros(),
        seek.as_micros()
    );
    updated
}
