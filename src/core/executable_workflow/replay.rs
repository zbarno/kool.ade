//! Pure projection of observed dependency-graph events. A prefix never dispatches work.
mod group;
pub use group::{ChildExecution, ChildState};
mod plan;
use super::{NodeType, PlannedGraph};
mod events;
pub use events::{ObservedEvent, ReviewedPlan, Transition};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NodeStatus {
    Pending,
    Running,
    Waiting,
    Succeeded,
}

#[derive(Debug, Eq, PartialEq)]
pub struct ExecutionView {
    pub child_attempts: BTreeMap<(String, Uuid), ChildExecution>,
    pub expanded_groups: BTreeMap<String, String>,
    pub reviewed_plans: BTreeMap<String, ReviewedPlan>,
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
            child_attempts: BTreeMap::new(),
            expanded_groups: BTreeMap::new(),
            reviewed_plans: BTreeMap::new(),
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
                self.request_plan_review(graph, node, subject)?
            }
            PlanReviewed {
                node,
                subject,
                evidence,
            } => self.record_plan_review(graph, node, subject, evidence)?,
            ApprovalRequested { node, subject } => {
                if !is_approval(graph, node) || !digest(subject) {
                    return Err("approval request has invalid node or subject".into());
                }
                if graph.template() == "feature-planning-v1" {
                    let expected = graph
                        .nodes()
                        .iter()
                        .find(|n| n.node_id == *node)
                        .and_then(|n| n.arguments["subject"]["node"].as_str())
                        .and_then(|id| self.artifacts.get(id)?.get("approved_artifact_ref"));
                    if expected != Some(subject) {
                        return Err("approval requires the independently reviewed snapshot".into());
                    }
                }
                self.advance(node, NodeStatus::Running, NodeStatus::Waiting)?;
                self.waiting_for.insert(node.clone(), subject.clone());
            }
            ApprovalRecorded {
                node,
                subject,
                receipt,
            } => {
                if graph.template() == "feature-planning-v1"
                    || !is_approval(graph, node)
                    || receipt.is_nil()
                    || self.waiting_for.get(node) != Some(subject)
                {
                    return Err("approval event does not match its durable wait".into());
                }
                self.advance(node, NodeStatus::Waiting, NodeStatus::Succeeded)?;
                self.waiting_for.remove(node);
            }
            PlanApprovalRecorded {
                node,
                subject,
                receipt,
            } => self.record_plan_approval(graph, node, subject, receipt)?,
            IntegrationReviewed {
                node,
                subject,
                digest: sha,
                approved,
            } => {
                let upstream = graph
                    .nodes()
                    .iter()
                    .find(|n| n.node_id == *node && n.node_type == NodeType::ReviewLoop)
                    .and_then(|n| n.arguments["subject"]["node"].as_str());
                if !digest(sha)
                    || upstream.and_then(|id| self.artifacts.get(id)?.get("validated_work_ref"))
                        != Some(subject)
                {
                    return Err("review result has no matching validated subject".into());
                }
                let target = if *approved {
                    NodeStatus::Succeeded
                } else {
                    NodeStatus::Waiting
                };
                self.advance(node, NodeStatus::Running, target)?;
                let output = if *approved {
                    "evidence_ref"
                } else {
                    "review_findings_ref"
                };
                self.artifacts
                    .entry(node.clone())
                    .or_default()
                    .insert(output.into(), sha.clone());
            }
            ValidationChecked {
                node,
                subject,
                digest: sha,
                passed,
            } => {
                let upstream = graph
                    .nodes()
                    .iter()
                    .find(|n| n.node_id == *node && n.node_type == NodeType::RepairLoop)
                    .and_then(|n| n.arguments["subject"]["node"].as_str());
                if !digest(sha)
                    || upstream.and_then(|id| self.artifacts.get(id)?.get("merged_work_ref"))
                        != Some(subject)
                {
                    return Err("validation result has no matching integrated subject".into());
                }
                let target = if *passed {
                    NodeStatus::Succeeded
                } else {
                    NodeStatus::Waiting
                };
                self.advance(node, NodeStatus::Running, target)?;
                let output = if *passed {
                    "validated_work_ref"
                } else {
                    "failed_validation_ref"
                };
                self.artifacts
                    .entry(node.clone())
                    .or_default()
                    .insert(output.into(), sha.clone());
            }
            GroupIntegrated {
                node,
                batch,
                digest: sha,
            } => {
                if !digest(sha)
                    || self.expanded_groups.get(node) != Some(batch)
                    || !self.child_attempts.keys().any(|(group, _)| group == node)
                    || self.child_attempts.iter().any(|((group, _), child)| {
                        group == node && !matches!(child.state, ChildState::Verified(_))
                    })
                {
                    return Err(
                        "group integration requires reviewed children in its expanded batch".into(),
                    );
                }
                self.advance(node, NodeStatus::Running, NodeStatus::Succeeded)?;
                self.artifacts
                    .entry(node.clone())
                    .or_default()
                    .insert("merged_work_ref".into(), sha.clone());
            }
            ChildStarted {
                node,
                task,
                attempt,
            } => self.start_child(node, *task, *attempt)?,
            ChildFinished {
                node,
                task,
                attempt,
                verified_head,
            } => self.finish_child(node, *task, *attempt, verified_head.as_deref())?,
            TaskGroupExpanded { node, digest } => self.expand_group(graph, node, digest)?,
            TaskGraphProduced { node, digest: sha } | WorkspacePrepared { node, digest: sha } => {
                let (capability, output) = if matches!(transition, TaskGraphProduced { .. }) {
                    ("implementation.decompose", "task_graph_ref")
                } else {
                    ("workspace.prepare", "workspace_ref")
                };
                if graph.template() != "feature-implementation-v1"
                    || !digest(sha)
                    || !graph.nodes().iter().any(|n| {
                        n.node_id == *node
                            && n.node_type == NodeType::Activity
                            && n.arguments.get("capability").and_then(|v| v.as_str())
                                == Some(capability)
                    })
                {
                    return Err("invalid implementation capability evidence".into());
                }
                self.advance(node, NodeStatus::Running, NodeStatus::Succeeded)?;
                self.artifacts
                    .entry(node.clone())
                    .or_default()
                    .insert(output.into(), sha.clone());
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
                if graph.template().starts_with("feature-")
                    && !graph
                        .nodes()
                        .iter()
                        .any(|n| n.node_id == *node && n.node_type == NodeType::Complete)
                {
                    return Err("Feature node requires its capability evidence".into());
                }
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
