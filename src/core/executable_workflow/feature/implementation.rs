//! Immutable handoff from a completed planning execution to implementation generation.
use super::*;
use crate::core::{executable_workflow::ReviewedPlan, lifecycle::plan_snapshot};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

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

impl ImplementationInput {
    pub(in crate::core::executable_workflow) fn sha256(
        &self,
    ) -> Result<String, crate::artifacts::planning_store::StoreError> {
        serde_json::to_vec(self)
            .map(|bytes| format!("{:x}", Sha256::digest(bytes)))
            .map_err(|error| {
                crate::artifacts::planning_store::StoreError::MalformedState(error.to_string())
            })
    }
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
    let root = crate::core::planning_work::load_one(store, key.task_intent)?;
    let intent = root
        .git_intents
        .get("root")
        .ok_or_else(|| anyhow::anyhow!("missing assigned Git intent"))?;
    let binding = root
        .planning_workflow
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("implementation assignment is unavailable"))?;
    anyhow::ensure!(
        binding.phase_run(key.task_intent, SourceFile::Implementation) == (key, execution)
            && binding.git_intent_revision.as_ref() == Some(&intent.approval_revision),
        "implementation assignment changed"
    );
    let input = planning_input(
        store,
        key.task_intent,
        &root,
        binding,
        binding.approved_plan_run(),
        intent,
    )?;
    if let Some(migration) = &binding.implementation_migration {
        super::super::revisions::migration::verify_active_implementation(
            store,
            key,
            execution,
            migration,
            &input.snapshot.content_hash,
            &input.git_intent.approval_revision,
            &input.sha256()?,
        )?;
    }
    Ok(input)
}

pub(crate) fn planning_git_intent(
    store: &PlanningStore,
    root: &crate::core::planning_work::Work,
    binding: &crate::core::executable_workflow::PlanningBinding,
) -> anyhow::Result<Option<GitIntentV1>> {
    let current = root.git_intents.get("root");
    if let Some(intent) = current {
        intent.validate()?;
        anyhow::ensure!(
            binding
                .git_intent_revision
                .as_ref()
                .is_none_or(|revision| revision == &intent.approval_revision),
            "Workflow Git intent changed."
        );
    }
    #[cfg(target_os = "linux")]
    if binding.pending_planning_run.is_some() {
        return super::super::revisions::replan::pending_git_intent(
            store,
            Uuid::parse_str(&root.uid)?,
            binding,
            current,
        );
    }
    let _ = store;
    Ok(current.cloned())
}

pub(in crate::core::executable_workflow) fn planning_input(
    store: &PlanningStore,
    task_intent: Uuid,
    root: &crate::core::planning_work::Work,
    binding: &crate::core::executable_workflow::PlanningBinding,
    run: crate::core::executable_workflow::PlanningRun,
    intent: &GitIntentV1,
) -> anyhow::Result<ImplementationInput> {
    let planning = DefinitionKey {
        phase: SourceFile::Planning,
        version: run.version,
        task_intent,
    };
    let definition = StoredDefinition::load_for_execution(store, planning)?;
    let events = WorkflowJournal::open(store, planning, run.execution)?.read()?;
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
    anyhow::ensure!(
        matches!(native::evidence::current(store, planning, run.execution, review_node, proposal)?, native::evidence::Evidence::Approved(e) if &e == reviewed_plan),
        "native authorization has changed"
    );
    let snapshot = plan_snapshot::load_persisted(store, &reviewed_plan.snapshot.to_string())?
        .ok_or_else(|| anyhow::anyhow!("approved snapshot is unavailable"))?;
    anyhow::ensure!(
        snapshot.content_hash == reviewed_plan.sha256
            && super::approval::current_selection(store, root, binding, &snapshot)?,
        "operator authorization changed"
    );
    let operator_receipt =
        super::approval::exact_operator_receipt(store, planning, &snapshot, &events)?
            .ok_or_else(|| anyhow::anyhow!("implementation requires exact plan approval"))?
            .clone();
    let approved_contract = super::approval::current_contract(store, &snapshot)?;
    Ok(ImplementationInput {
        task_intent,
        planning_execution: run.execution,
        planning_graph: definition.graph.digest().into(),
        reviewed_plan: reviewed_plan.clone(),
        operator_receipt,
        git_intent: intent.clone(),
        snapshot,
        approved_contract,
    })
}
