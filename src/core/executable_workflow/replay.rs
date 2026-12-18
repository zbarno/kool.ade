//! Pure projection of observed dependency-graph events. A prefix never dispatches work.
mod aggregate;
mod control;
pub use control::RunControl;
mod group;
pub use group::{ChildExecution, ChildState};
mod plan;
mod publication;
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
    pub validation_retries: BTreeMap<String, usize>,
    pub runtime_qa_retried: BTreeSet<String>,
    runtime_qa_outcomes: BTreeMap<String, crate::runtime_qa::QaOutcome>,
    pub child_attempts: BTreeMap<(String, Uuid), ChildExecution>,
    pub expanded_groups: BTreeMap<String, String>,
    reconciliation_sequences: BTreeMap<String, u64>,
    pub plan_repair_results: BTreeMap<Uuid, crate::core::lifecycle::PlanRepairResult>,
    pub plan_remediations: BTreeMap<Uuid, String>,
    pub plan_review_attempts:
        BTreeMap<String, Vec<crate::core::lifecycle::plan_snapshot::PlanReviewObservation>>,
    pub reviewed_plans: BTreeMap<String, ReviewedPlan>,
    pub artifacts: BTreeMap<String, BTreeMap<String, String>>,
    pub control: RunControl,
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
            validation_retries: BTreeMap::new(),
            runtime_qa_retried: BTreeSet::new(),
            runtime_qa_outcomes: BTreeMap::new(),
            child_attempts: BTreeMap::new(),
            expanded_groups: BTreeMap::new(),
            reconciliation_sequences: BTreeMap::new(),
            reviewed_plans: BTreeMap::new(),
            plan_remediations: BTreeMap::new(),
            plan_repair_results: BTreeMap::new(),
            plan_review_attempts: BTreeMap::new(),
            artifacts: BTreeMap::new(),
            control: RunControl::Running,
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
            view.apply(graph, execution, &event.transition)?;
        }
        Ok(view)
    }

    fn apply(
        &mut self,
        graph: &PlannedGraph,
        execution: Uuid,
        transition: &Transition,
    ) -> Result<(), String> {
        use Transition::*;
        if self.completed || !self.active && !matches!(transition, Activated) {
            return Err("transition outside active workflow".into());
        }
        self.check_supersession(execution, transition)?;
        if self.control.apply(transition)? {
            return Ok(());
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
            PlanReviewObserved {
                node,
                subject,
                attempt,
            } => self.observe_plan_review(graph, node, subject, attempt)?,
            PlanRemediationObserved {
                node,
                subject,
                receipt,
                disposition_sha256,
                result,
            } => {
                self.observe_remediation(
                    node,
                    subject,
                    *receipt,
                    disposition_sha256,
                    result.as_deref(),
                )?;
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
            PullRequestOpened { .. }
            | HostedChecksObserved { .. }
            | PublicationAuthorized { .. }
            | PublicationPrepared { .. } => self.publication(graph, execution, transition)?,
            IntegrationReviewed { .. }
            | ValidationRepairApplied { .. }
            | ValidationOutcomeUnknown { .. }
            | ValidationChecked { .. }
            | GroupIntegrated { .. }
            | SpecificationReconciled { .. }
            | RuntimeQaReported { .. }
            | RuntimeQaRetryPrepared { .. }
            | RuntimeArtifactsVerified { .. }
            | RuntimeQaAssigned { .. } => self.aggregate(graph, transition)?,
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
            ChildRemoteRecoveryObserved {
                node,
                task,
                attempt,
                remote_execution,
                state,
            } => self.observe_child_recovery(node, *task, *attempt, *remote_execution, *state)?,
            ChildRemoteRecoveryResolved {
                node,
                task,
                attempt,
                remote_execution,
                state,
                proof_digest,
            } => self.resolve_child_recovery(
                node,
                *task,
                *attempt,
                *remote_execution,
                *state,
                proof_digest,
            )?,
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

pub(super) fn digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
