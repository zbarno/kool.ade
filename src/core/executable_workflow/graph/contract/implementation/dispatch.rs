//! Check cardinalities of operations selected by first-match v1 dispatch.
use super::super::*;

fn exactly_one(
    graph: &Candidate,
    label: &str,
    matches: impl Fn(&Node) -> bool,
) -> Result<(), String> {
    match graph.nodes.iter().filter(|node| matches(node)).count() {
        0 => Err(format!(
            "feature-implementation-v1 requires one {label}; add the missing node"
        )),
        1 => Ok(()),
        _ => Err(format!(
            "feature-implementation-v1 supports one {label}; remove duplicate nodes so dispatch has one assignment"
        )),
    }
}

pub(in crate::core::executable_workflow::graph::contract) fn validate_dispatch_shape(
    graph: &Candidate,
) -> Result<(), String> {
    let capability = |name: &'static str| {
        move |node: &Node| node.arguments.get("capability").and_then(Value::as_str) == Some(name)
    };
    exactly_one(
        graph,
        "workspace.prepare activity",
        capability("workspace.prepare"),
    )?;
    exactly_one(
        graph,
        "implementation.decompose activity",
        capability("implementation.decompose"),
    )?;
    exactly_one(graph, "TaskGroup", |node| {
        node.node_type == NodeType::TaskGroup
    })?;
    exactly_one(graph, "RepairLoop", |node| {
        node.node_type == NodeType::RepairLoop
    })?;
    exactly_one(graph, "ReviewLoop", |node| {
        node.node_type == NodeType::ReviewLoop
    })?;
    exactly_one(
        graph,
        "qa.execute_required activity",
        capability("qa.execute_required"),
    )?;
    exactly_one(
        graph,
        "specification.reconcile activity",
        capability("specification.reconcile"),
    )?;
    exactly_one(
        graph,
        "github.publish_pr_if_authorized activity",
        capability("github.publish_pr_if_authorized"),
    )?;

    let observers = graph.nodes.iter().filter(|node| {
        node.arguments.get("capability").and_then(Value::as_str) == Some("github.observe_checks")
    });
    if observers.count() > 1 {
        return Err(
            "feature-implementation-v1 supports at most one github.observe_checks activity; remove the duplicate observer".into(),
        );
    }
    Ok(())
}
