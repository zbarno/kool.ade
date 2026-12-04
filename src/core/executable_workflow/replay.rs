//! Pure projection of observed dependency-graph events. A prefix never dispatches work.
use super::{NodeType, PlannedGraph};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NodeStatus {
    Pending,
    Running,
    Waiting,
    Succeeded,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case", tag = "type", deny_unknown_fields)]
pub enum Transition {
    Activated,
    Started {
        node: String,
    },
    PlanReviewRequested {
        node: String,
        subject: String,
    },
    ApprovalRequested {
        node: String,
        subject: String,
    },
    ApprovalRecorded {
        node: String,
        subject: String,
        receipt: Uuid,
    },
    ArtifactProduced {
        node: String,
        output: String,
        digest: String,
    },
    Succeeded {
        node: String,
    },
    Traversed {
        edge: String,
    },
    Completed,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ObservedEvent {
    pub schema_version: u32,
    pub execution: Uuid,
    pub graph_digest: String,
    pub sequence: u64,
    pub observed_at: chrono::DateTime<chrono::Utc>,
    pub transition: Transition,
}

#[derive(Debug, Eq, PartialEq)]
pub struct ExecutionView {
    pub artifacts: BTreeMap<String, BTreeMap<String, String>>,
    pub active: bool,
    pub completed: bool,
    pub nodes: BTreeMap<String, NodeStatus>,
    pub traversed: BTreeSet<String>,
    pub waiting_for: BTreeMap<String, String>,
}

impl ExecutionView {
    pub fn replay(
        graph: &PlannedGraph,
        execution: Uuid,
        prefix: &[ObservedEvent],
    ) -> Result<Self, String> {
        let mut view = Self {
            artifacts: BTreeMap::new(),
            active: false,
            completed: false,
            nodes: graph
                .nodes()
                .iter()
                .map(|node| (node.node_id.clone(), NodeStatus::Pending))
                .collect(),
            traversed: BTreeSet::new(),
            waiting_for: BTreeMap::new(),
        };
        for (index, event) in prefix.iter().enumerate() {
            if event.schema_version != 1
                || event.graph_digest != graph.digest()
                || event.execution != execution
                || event.sequence != index as u64 + 1
            {
                return Err("workflow event identity or sequence mismatch".into());
            }
            view.apply(graph, &event.transition)?;
        }
        Ok(view)
    }

    fn apply(&mut self, graph: &PlannedGraph, transition: &Transition) -> Result<(), String> {
        use Transition::*;
        if self.completed || !self.active && !matches!(transition, Activated) {
            return Err("transition outside active workflow".into());
        }
        match transition {
            Activated if !self.active => self.active = true,
            Started { node } => {
                if graph
                    .edges()
                    .iter()
                    .filter(|edge| edge.to == *node)
                    .any(|edge| !self.traversed.contains(&edge.edge_id))
                {
                    return Err("node started before its dependencies were satisfied".into());
                }
                self.advance(node, NodeStatus::Pending, NodeStatus::Running)?;
            }
            Traversed { edge } => {
                let edge = graph
                    .edges()
                    .iter()
                    .find(|item| item.edge_id == *edge)
                    .ok_or("edge absent from graph")?;
                if self.nodes[&edge.from] != NodeStatus::Succeeded
                    || self.nodes[&edge.to] != NodeStatus::Pending
                    || !self.traversed.insert(edge.edge_id.clone())
                {
                    return Err("dependency traversal disagrees with node states".into());
                }
            }
            PlanReviewRequested { node, subject } => {
                let producer = graph
                    .nodes()
                    .iter()
                    .find(|n| n.node_id == *node && n.node_type == NodeType::ReviewLoop)
                    .and_then(|review| review.arguments["subject"]["node"].as_str());
                let expected = producer.and_then(|id| self.artifacts.get(id)?.get("artifact_ref"));
                if graph.template() != "feature-planning-v1" || expected != Some(subject) {
                    return Err("plan review subject differs from its recorded input".into());
                }
                self.advance(node, NodeStatus::Running, NodeStatus::Waiting)?;
                self.waiting_for.insert(node.clone(), subject.clone());
            }
            ApprovalRequested { node, subject } => {
                if !is_approval(graph, node) || !digest(subject) {
                    return Err("approval request has invalid node or subject".into());
                }
                self.advance(node, NodeStatus::Running, NodeStatus::Waiting)?;
                self.waiting_for.insert(node.clone(), subject.clone());
            }
            ApprovalRecorded {
                node,
                subject,
                receipt,
            } => {
                if !is_approval(graph, node)
                    || receipt.is_nil()
                    || self.waiting_for.get(node) != Some(subject)
                {
                    return Err("approval event does not match its durable wait".into());
                }
                self.advance(node, NodeStatus::Waiting, NodeStatus::Succeeded)?;
                self.waiting_for.remove(node);
            }
            ArtifactProduced {
                node,
                output,
                digest: hash,
            } => {
                let producer = graph
                    .nodes()
                    .iter()
                    .find(|n| n.node_id == *node)
                    .ok_or("unknown artifact producer")?;
                let permitted = match producer.node_type {
                    NodeType::Activity => {
                        producer
                            .arguments
                            .get("capability")
                            .and_then(|v| v.as_str())
                            == Some("repository.inspect")
                    }
                    NodeType::Agent => matches!(
                        producer.arguments.get("operation").and_then(|v| v.as_str()),
                        Some("specification.generate" | "planning.generate")
                    ),
                    _ => false,
                };
                if graph.template() != "feature-planning-v1"
                    || !permitted
                    || output != "artifact_ref"
                    || !digest(hash)
                {
                    return Err("invalid planning artifact output".into());
                }
                self.advance(node, NodeStatus::Running, NodeStatus::Succeeded)?;
                self.artifacts
                    .entry(node.clone())
                    .or_default()
                    .insert(output.clone(), hash.clone());
            }
            Succeeded { node } => {
                if is_approval(graph, node)
                    || graph
                        .nodes()
                        .iter()
                        .any(|n| n.node_id == *node && n.node_type == NodeType::ReviewLoop)
                {
                    return Err("gate node requires a receipt".into());
                }
                self.advance(node, NodeStatus::Running, NodeStatus::Succeeded)?;
            }
            Completed
                if self
                    .nodes
                    .values()
                    .all(|status| *status == NodeStatus::Succeeded) =>
            {
                self.completed = true;
                self.active = false;
            }
            _ => return Err("unexpected workflow transition".into()),
        }
        Ok(())
    }

    fn advance(
        &mut self,
        node: &str,
        expected: NodeStatus,
        next: NodeStatus,
    ) -> Result<(), String> {
        let status = self.nodes.get_mut(node).ok_or("node absent from graph")?;
        if *status != expected {
            return Err("unexpected workflow node state".into());
        }
        *status = next;
        Ok(())
    }
}

fn is_approval(graph: &PlannedGraph, id: &str) -> bool {
    graph
        .nodes()
        .iter()
        .any(|node| node.node_id == id && node.node_type == NodeType::Approval)
}

fn digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
