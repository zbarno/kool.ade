//! Immutable handoff from a completed planning execution to implementation generation.
use super::*;
use crate::core::{executable_workflow::ReviewedPlan, lifecycle::plan_snapshot};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ImplementationInput {
    pub task_intent: Uuid,
    pub planning_execution: Uuid,
    pub planning_graph: String,
    pub reviewed_plan: ReviewedPlan,
    pub operator_receipt: crate::core::lifecycle::GateReceipt,
    pub git_intent: GitIntentV1,
    pub snapshot: plan_snapshot::PlanSnapshotV1,
    pub approved_contract: String,
}

pub fn implementation_input(
    store: &PlanningStore,
    key: DefinitionKey,
    execution: Uuid,
) -> anyhow::Result<ImplementationInput> {
    anyhow::ensure!(
        key.phase == SourceFile::Implementation,
        "expected implementation phase"
    );
    let planning = DefinitionKey {
        phase: SourceFile::Planning,
        ..key
    };
    let definition = StoredDefinition::load_for_execution(store, planning)?;
    let events = WorkflowJournal::open(store, planning, execution)?.read()?;
    anyhow::ensure!(
        matches!(
            events.last().map(|e| &e.transition),
            Some(Transition::Completed)
        ),
        "planning is incomplete"
    );
    let (review_node, proposal, reviewed_plan) = events
        .iter()
        .find_map(|e| match &e.transition {
            Transition::PlanReviewed {
                node,
                subject,
                evidence,
            } => Some((node, subject, evidence)),
            _ => None,
        })
        .ok_or_else(|| anyhow::anyhow!("missing reviewed plan"))?;
    let operator_receipt = events
        .iter()
        .find_map(|e| match &e.transition {
            Transition::PlanApprovalRecorded {
                subject, receipt, ..
            } if subject == &reviewed_plan.sha256
                && receipt.subject_uid == reviewed_plan.snapshot.to_string() =>
            {
                Some((**receipt).clone())
            }
            _ => None,
        })
        .ok_or_else(|| anyhow::anyhow!("implementation requires exact plan approval"))?;
    anyhow::ensure!(
        matches!(native::evidence::current(store, planning, execution, review_node, proposal)?, native::evidence::Evidence::Approved(e) if &e == reviewed_plan),
        "native authorization has changed"
    );
    let snapshot = plan_snapshot::load_persisted(store, &reviewed_plan.snapshot.to_string())?
        .ok_or_else(|| anyhow::anyhow!("approved snapshot is unavailable"))?;
    anyhow::ensure!(
        snapshot.content_hash == reviewed_plan.sha256 && operator_approved(store, &snapshot)?,
        "operator authorization changed"
    );
    let approved_contract = super::approval::current_contract(store, &snapshot)?;
    let root = crate::core::planning_work::load_one(store, key.task_intent)?;
    let intent = root
        .git_intents
        .get("root")
        .ok_or_else(|| anyhow::anyhow!("missing assigned Git intent"))?;
    anyhow::ensure!(
        root.planning_workflow
            .as_ref()
            .is_some_and(|binding| binding.execution == execution
                && binding.git_intent_revision.as_ref() == Some(&intent.approval_revision)),
        "implementation assignment changed"
    );
    Ok(ImplementationInput {
        task_intent: key.task_intent,
        planning_execution: execution,
        planning_graph: definition.graph.digest().into(),
        reviewed_plan: reviewed_plan.clone(),
        operator_receipt,
        git_intent: intent.clone(),
        snapshot,
        approved_contract,
    })
}
