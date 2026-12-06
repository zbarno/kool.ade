use crate::core::executable_workflow::{ExecutionView, Node, NodeStatus, NodeType};

pub(super) const TASK_GENERATION_WAIT: &str =
    "Waiting for the approved task list. Open the Generate tasks card for the next step.";

pub(super) fn awaiting_task_generation(view: &ExecutionView, node: &Node) -> bool {
    view.nodes[&node.node_id] == NodeStatus::Running
        && node.node_type == NodeType::Activity
        && node
            .arguments
            .get("capability")
            .and_then(|value| value.as_str())
            == Some("implementation.decompose")
}

pub(super) fn displayed(view: &ExecutionView, node: &Node) -> NodeStatus {
    // Started delegates to the native Generate tasks card. The graph waits for
    // that card's verified batch even though the reducer keeps the node active.
    if awaiting_task_generation(view, node) {
        NodeStatus::Waiting
    } else {
        view.nodes[&node.node_id]
    }
}
