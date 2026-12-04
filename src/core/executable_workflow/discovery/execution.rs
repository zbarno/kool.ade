//! Executes the deterministic discovery fixture only. Approval here acknowledges
//! a fixture report and never authorizes implementation or publication.
use super::DiscoveryPlan;
use crate::{
    artifacts::planning_store::{PlanningStore, StoreError},
    core::executable_workflow::{
        DefinitionKey, ExecutionView, NodeStatus, ObservedEvent, StoredDefinition, Transition,
        WorkflowJournal,
    },
};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::io::ErrorKind;
use uuid::Uuid;

#[derive(Debug, PartialEq, Eq)]
pub enum DiscoveryProgress {
    Advanced,
    AwaitingReview { subject: String },
    Completed,
}

#[derive(Serialize)]
struct DiscoveryReport<'a> {
    schema_version: u32,
    task_intent: Uuid,
    execution: Uuid,
    graph: &'a str,
    producer: &'a str,
    summary: &'static str,
}

fn report(
    store: &PlanningStore,
    key: DefinitionKey,
    execution: Uuid,
    graph: &str,
    producer: &str,
) -> Result<String, StoreError> {
    let report = DiscoveryReport {
        schema_version: 1,
        task_intent: key.task_intent,
        execution,
        graph,
        producer,
        summary: "The discovery fixture completed. No repository commands were requested.",
    };
    let bytes =
        serde_json::to_vec(&report).map_err(|e| StoreError::MalformedState(e.to_string()))?;
    let subject = format!("{:x}", Sha256::digest(&bytes));
    let path = format!("{}/reports/{execution}/{subject}.json", key.directory());
    match store.atomic_create(&path, &bytes) {
        Err(StoreError::Io { source, .. }) if source.kind() == ErrorKind::AlreadyExists => {
            if store.read(&path)? != bytes {
                return Err(StoreError::MalformedState(
                    "discovery report content changed".into(),
                ));
            }
        }
        other => other?,
    }
    Ok(subject)
}

pub fn advance(
    store: &PlanningStore,
    key: DefinitionKey,
    execution: Uuid,
) -> Result<DiscoveryProgress, StoreError> {
    let definition = StoredDefinition::load(store, key)?;
    let graph = &definition.graph;
    let plan = DiscoveryPlan::validate(graph).map_err(StoreError::MalformedState)?;
    let journal = WorkflowJournal::open(store, key, execution)?;
    let history = journal.read()?;
    let view =
        ExecutionView::replay(graph, execution, &history).map_err(StoreError::MalformedState)?;
    if view.completed {
        return Ok(DiscoveryProgress::Completed);
    }
    let edge_to = |node: &str| {
        graph
            .edges()
            .iter()
            .find(|edge| edge.to == node)
            .expect("validated discovery path")
            .edge_id
            .clone()
    };
    let transition = if !view.active {
        Transition::Activated
    } else if view.nodes[plan.discover] == NodeStatus::Pending {
        Transition::Started {
            node: plan.discover.into(),
        }
    } else if view.nodes[plan.discover] == NodeStatus::Running {
        report(store, key, execution, graph.digest(), plan.discover)?;
        Transition::Succeeded {
            node: plan.discover.into(),
        }
    } else if !view.traversed.contains(&edge_to(plan.approve)) {
        Transition::Traversed {
            edge: edge_to(plan.approve),
        }
    } else if view.nodes[plan.approve] == NodeStatus::Pending {
        Transition::Started {
            node: plan.approve.into(),
        }
    } else if view.nodes[plan.approve] == NodeStatus::Running {
        Transition::ApprovalRequested {
            node: plan.approve.into(),
            subject: report(store, key, execution, graph.digest(), plan.discover)?,
        }
    } else if let Some(subject) = view.waiting_for.get(plan.approve) {
        return Ok(DiscoveryProgress::AwaitingReview {
            subject: subject.clone(),
        });
    } else if !view.traversed.contains(&edge_to(plan.complete)) {
        Transition::Traversed {
            edge: edge_to(plan.complete),
        }
    } else if view.nodes[plan.complete] == NodeStatus::Pending {
        Transition::Started {
            node: plan.complete.into(),
        }
    } else if view.nodes[plan.complete] == NodeStatus::Running {
        Transition::Succeeded {
            node: plan.complete.into(),
        }
    } else {
        Transition::Completed
    };
    journal.append(ObservedEvent {
        schema_version: 1,
        execution,
        graph_digest: graph.digest().into(),
        sequence: history.len() as u64 + 1,
        observed_at: chrono::Utc::now(),
        transition,
    })?;
    Ok(DiscoveryProgress::Advanced)
}

/// Called by the operator action for the displayed report. An old view cannot
/// approve another execution, artifact or graph version.
pub fn approve(
    store: &PlanningStore,
    key: DefinitionKey,
    execution: Uuid,
    expected_subject: &str,
) -> Result<(), StoreError> {
    let definition = StoredDefinition::load(store, key)?;
    let graph = &definition.graph;
    let plan = DiscoveryPlan::validate(graph).map_err(StoreError::MalformedState)?;
    let journal = WorkflowJournal::open(store, key, execution)?;
    let history = journal.read()?;
    let view =
        ExecutionView::replay(graph, execution, &history).map_err(StoreError::MalformedState)?;
    if view.waiting_for.get(plan.approve).map(String::as_str) != Some(expected_subject) {
        return Err(StoreError::MalformedState(
            "this report is no longer awaiting review".into(),
        ));
    }
    let path = format!(
        "{}/reports/{execution}/{expected_subject}.json",
        key.directory()
    );
    let digest = format!("{:x}", Sha256::digest(store.read(path)?));
    if digest != expected_subject {
        return Err(StoreError::MalformedState(
            "reviewed report digest changed".into(),
        ));
    }
    journal.append(ObservedEvent {
        schema_version: 1,
        execution,
        graph_digest: graph.digest().into(),
        sequence: history.len() as u64 + 1,
        observed_at: chrono::Utc::now(),
        transition: Transition::ApprovalRecorded {
            node: plan.approve.into(),
            subject: digest,
            receipt: Uuid::new_v4(),
        },
    })
}
