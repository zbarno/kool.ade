//! Planning graph dispatch. Every operation is selected from a validated graph
//! and receives its task's controller-owned workspace and Git intent.
use super::{
    DefinitionKey, ExecutionView, Node, NodeStatus, NodeType, ObservedEvent, SourceFile,
    StoredDefinition, Transition, WorkflowJournal,
};
use crate::{
    artifacts::planning_store::PlanningStore,
    core::{git_intent::GitIntentV1, project_repos::ProjectManifest},
};
use std::{
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
};
use uuid::Uuid;

mod approval;
pub(crate) use approval::operator_approved;
pub use approval::{approve, presentation as reviewed_presentation};
pub(crate) use implementation::planning_git_intent;
mod artifacts;
mod validation_attempt;
pub use artifacts::read_presentation;
pub mod decomposition;
mod dispatch;
#[cfg(target_os = "linux")]
pub(crate) use dispatch::checked_input;
mod draft;
pub(crate) mod group;
pub use group::{GroupMember, members as group_members};
mod implementation;
#[cfg(target_os = "linux")]
pub(in crate::core::executable_workflow) use implementation::planning_input;
mod observation;
mod workspace;
pub use workspace::prepare_workspace;
mod inspection;
pub use implementation::{ImplementationInput, implementation_input};
mod native;
pub use draft::DraftInput;
pub use native::{PlanInvocation, bind_native_plan};

pub struct Assignment {
    pub store: PlanningStore,
    pub key: DefinitionKey,
    pub execution: Uuid,
    pub repo: PathBuf,
    pub repositories: ProjectManifest,
    pub intent: GitIntentV1,
}

impl Assignment {
    pub fn run(
        &self,
        cancel: &AtomicBool,
        mut generate: impl FnMut(DraftInput) -> anyhow::Result<String>,
    ) -> anyhow::Result<super::PlanningStage> {
        loop {
            anyhow::ensure!(!cancel.load(Ordering::Acquire), "planning cancelled");
            if let Some(stage) = self.step(cancel, &mut generate)? {
                return Ok(stage);
            }
        }
    }
    fn step(
        &self,
        cancel: &AtomicBool,
        generate: impl FnOnce(DraftInput) -> anyhow::Result<String>,
    ) -> anyhow::Result<Option<super::PlanningStage>> {
        self.intent.validate()?;
        anyhow::ensure!(
            self.intent.repository_id == "root",
            "expected the assigned root repository"
        );
        let definition = StoredDefinition::load(&self.store, self.key)?;
        let graph = &definition.graph;
        anyhow::ensure!(
            graph.template() == "feature-planning-v1" && self.key.phase == SourceFile::Planning,
            "unexpected planning template"
        );
        graph
            .validate_phase_contract(self.key.phase)
            .map_err(anyhow::Error::msg)?;
        let journal = WorkflowJournal::open(&self.store, self.key, self.execution)?;
        let events = journal.read()?;
        let view =
            ExecutionView::replay(graph, self.execution, &events).map_err(anyhow::Error::msg)?;
        if !view.control.allows_dispatch() {
            return Ok(Some(super::PlanningStage::Running));
        }
        if view.completed {
            return Ok(Some(super::PlanningStage::PlanApproved));
        }
        let transition = if view
            .nodes
            .values()
            .all(|status| *status == NodeStatus::Succeeded)
        {
            Transition::Completed
        } else if !view.active {
            Transition::Activated
        } else if let Some(edge) = graph.edges().iter().find(|e| {
            view.nodes[&e.from] == NodeStatus::Succeeded && !view.traversed.contains(&e.edge_id)
        }) {
            Transition::Traversed {
                edge: edge.edge_id.clone(),
            }
        } else {
            let node = graph
                .nodes()
                .iter()
                .find(|n| {
                    matches!(
                        view.nodes[&n.node_id],
                        NodeStatus::Running | NodeStatus::Waiting
                    )
                })
                .or_else(|| {
                    graph.nodes().iter().find(|n| {
                        view.nodes[&n.node_id] == NodeStatus::Pending
                            && graph
                                .edges()
                                .iter()
                                .filter(|e| e.to == n.node_id)
                                .all(|e| view.traversed.contains(&e.edge_id))
                    })
                })
                .ok_or_else(|| anyhow::anyhow!("Feature planning has no dispatchable node"))?;
            if node.node_type == NodeType::ReviewLoop {
                let producer = node.arguments["subject"]["node"]
                    .as_str()
                    .ok_or_else(|| anyhow::anyhow!("review has no plan input"))?;
                let subject = view
                    .artifacts
                    .get(producer)
                    .and_then(|outputs| outputs.get("artifact_ref"))
                    .ok_or_else(|| anyhow::anyhow!("review has no recorded plan artifact"))?;
                match view.nodes[&node.node_id] {
                    NodeStatus::Pending => Transition::Started {
                        node: node.node_id.clone(),
                    },
                    NodeStatus::Running => Transition::PlanReviewRequested {
                        node: node.node_id.clone(),
                        subject: subject.clone(),
                    },
                    NodeStatus::Waiting => match native::evidence::at_wait(
                        &self.store,
                        self.key,
                        self.execution,
                        &node.node_id,
                        subject,
                        &view,
                    )? {
                        native::evidence::Evidence::Remediated {
                            receipt,
                            digest,
                            result,
                        } => Transition::PlanRemediationObserved {
                            node: node.node_id.clone(),
                            subject: subject.clone(),
                            receipt,
                            disposition_sha256: digest,
                            result,
                        },
                        native::evidence::Evidence::Observed(attempt) => {
                            Transition::PlanReviewObserved {
                                node: node.node_id.clone(),
                                subject: subject.clone(),
                                attempt,
                            }
                        }
                        native::evidence::Evidence::Unbound => {
                            return Ok(Some(super::PlanningStage::PlanReviewReady {
                                node: node.node_id.clone(),
                                subject: subject.clone(),
                            }));
                        }
                        native::evidence::Evidence::Waiting => {
                            return Ok(Some(super::PlanningStage::NativePlanReview {
                                node: node.node_id.clone(),
                                subject: subject.clone(),
                            }));
                        }
                        native::evidence::Evidence::Approved(evidence) => {
                            Transition::PlanReviewed {
                                node: node.node_id.clone(),
                                subject: subject.clone(),
                                evidence,
                            }
                        }
                    },
                    NodeStatus::Succeeded => anyhow::bail!("completed review cannot be dispatched"),
                }
            } else if node.node_type == NodeType::Complete {
                match view.nodes[&node.node_id] {
                    NodeStatus::Pending => Transition::Started {
                        node: node.node_id.clone(),
                    },
                    NodeStatus::Running => Transition::Succeeded {
                        node: node.node_id.clone(),
                    },
                    _ => anyhow::bail!("unexpected completion state"),
                }
            } else if node.node_type == NodeType::Approval {
                let reviewed = node.arguments["subject"]["node"]
                    .as_str()
                    .ok_or_else(|| anyhow::anyhow!("approval subject is missing"))?;
                let subject = view
                    .artifacts
                    .get(reviewed)
                    .and_then(|outputs| outputs.get("approved_artifact_ref"))
                    .ok_or_else(|| anyhow::anyhow!("approval lacks the reviewed artifact"))?
                    .clone();
                match view.nodes[&node.node_id] {
                    NodeStatus::Pending => Transition::Started {
                        node: node.node_id.clone(),
                    },
                    NodeStatus::Running => Transition::ApprovalRequested {
                        node: node.node_id.clone(),
                        subject,
                    },
                    NodeStatus::Waiting => {
                        return Ok(Some(super::PlanningStage::AwaitingPlanApproval {
                            node: node.node_id.clone(),
                            subject,
                        }));
                    }
                    NodeStatus::Succeeded => {
                        anyhow::bail!("completed approval cannot be dispatched")
                    }
                }
            } else {
                anyhow::ensure!(
                    matches!(node.node_type, NodeType::Activity | NodeType::Agent),
                    "no planning adapter for {:?}",
                    node.node_type
                );
                if view.nodes[&node.node_id] == NodeStatus::Pending {
                    Transition::Started {
                        node: node.node_id.clone(),
                    }
                } else {
                    let digest = match node.node_type {
                        NodeType::Activity => self.inspect(graph.digest(), node, cancel)?,
                        NodeType::Agent => {
                            self.draft(graph.digest(), node, &view, cancel, generate)?
                        }
                        _ => unreachable!("validated dispatch"),
                    };
                    Transition::ArtifactProduced {
                        node: node.node_id.clone(),
                        output: "artifact_ref".into(),
                        digest,
                    }
                }
            }
        };
        anyhow::ensure!(!cancel.load(Ordering::Acquire), "workflow cancelled");
        observation::append(
            &journal,
            ObservedEvent {
                schema_version: 1,
                execution: self.execution,
                graph_digest: graph.digest().into(),
                sequence: events.len() as u64 + 1,
                observed_at: chrono::Utc::now(),
                transition,
            },
        )?;
        Ok(None)
    }
}

#[cfg(target_os = "linux")]
pub(crate) mod validation;

#[cfg(target_os = "linux")]
pub(crate) mod review;

#[cfg(target_os = "linux")]
pub(crate) mod qa;

#[cfg(target_os = "linux")]
pub(crate) mod publication;
#[cfg(target_os = "linux")]
pub(crate) mod reconciliation;
