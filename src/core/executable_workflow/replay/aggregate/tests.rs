use super::*;
use crate::{
    core::executable_workflow::{SourceFile, WorkflowSource},
    runtime_qa::QaOutcome,
};

#[test]
fn runtime_qa_retry_requires_exact_prior_evidence_and_a_fresh_request() {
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
    let node = graph
        .nodes()
        .iter()
        .find(|node| {
            node.arguments
                .get("capability")
                .and_then(|value| value.as_str())
                == Some("qa.execute_required")
        })
        .unwrap()
        .node_id
        .clone();
    let mut view = ExecutionView::replay(&graph, Uuid::new_v4(), &[]).unwrap();
    view.nodes.insert(node.clone(), NodeStatus::Running);
    let original = "a".repeat(64);
    let failed = "b".repeat(64);
    let replacement = "c".repeat(64);
    view.artifacts
        .entry(node.clone())
        .or_default()
        .insert("runtime_request_ref".into(), original.clone());
    let report = |request: &str, digest: &str, outcome| Transition::RuntimeQaReported {
        node: node.clone(),
        request: request.into(),
        digest: digest.into(),
        outcome,
    };
    let retry = |prior: &str, next: &str| Transition::RuntimeQaRetryPrepared {
        node: node.clone(),
        prior_report: prior.into(),
        request: next.into(),
    };
    view.aggregate(
        &graph,
        &report(&original, &failed, QaOutcome::InfrastructureBlocked),
    )
    .unwrap();
    assert!(
        view.aggregate(&graph, &retry(&"d".repeat(64), &replacement))
            .is_err()
    );
    assert!(view.aggregate(&graph, &retry(&failed, &original)).is_err());
    view.aggregate(&graph, &retry(&failed, &replacement))
        .unwrap();
    assert_eq!(view.nodes[&node], NodeStatus::Running);
    assert!(!view.artifacts[&node].contains_key("qa_findings_ref"));
    assert!(
        view.aggregate(&graph, &report(&original, &"d".repeat(64), QaOutcome::Pass),)
            .is_err()
    );
    view.aggregate(
        &graph,
        &report(&replacement, &"e".repeat(64), QaOutcome::Incomplete),
    )
    .unwrap();
    assert!(
        view.aggregate(&graph, &retry(&"e".repeat(64), &"f".repeat(64)))
            .is_err()
    );
}
