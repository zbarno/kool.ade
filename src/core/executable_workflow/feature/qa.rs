//! Bind Runtime QA to the independently reviewed combined revision and the approved plan.
use super::*;
pub(crate) mod recipes;
pub(crate) mod report;
pub(crate) mod retry;
mod verified;
use crate::core::lifecycle::plan_snapshot::PlanRequirementV1;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{collections::BTreeSet, path::Path, sync::Arc};
pub(crate) use verified::passed;

#[derive(Serialize, Deserialize, Eq, PartialEq, Debug)]
#[serde(deny_unknown_fields)]
pub(crate) struct Assignment {
    pub schema_version: u16,
    pub operation: Uuid,
    pub execution: Uuid,
    pub task: Uuid,
    pub project: Uuid,
    pub feature: String,
    pub node: String,
    pub graph: String,
    pub repository: String,
    pub source: String,
    pub head: String,
    pub diff_sha256: String,
    pub review_subject: String,
    pub review_evidence: String,
    pub validation: String,
    pub authors: BTreeSet<(String, String)>,
    pub code_reviewer: (String, String),
    pub plan: String,
    pub requirements: Vec<PlanRequirementV1>,
    pub acceptance_criteria: Vec<String>,
}

pub(crate) fn prepare(
    store: &PlanningStore,
    code: &Path,
    key: DefinitionKey,
    execution: Uuid,
    cancel: Arc<AtomicBool>,
) -> anyhow::Result<Assignment> {
    let lock_path = store.resolve(Path::new(&format!(
        "{}/executions/{execution}-runtime-qa.lock",
        key.directory()
    )))?;
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(lock_path)?;
    lock.lock()?;
    let definition = StoredDefinition::load_for_execution(store, key)?;
    let graph = &definition.graph;
    let node = graph
        .nodes()
        .iter()
        .find(|node| {
            node.arguments.get("capability").and_then(|c| c.as_str()) == Some("qa.execute_required")
        })
        .ok_or_else(|| anyhow::anyhow!("missing Runtime QA activity"))?;
    let producer = node.arguments["inputs"]["review"]["node"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("missing aggregate review producer"))?;
    let journal = WorkflowJournal::open(store, key, execution)?;
    let view =
        ExecutionView::replay(graph, execution, &journal.read()?).map_err(anyhow::Error::msg)?;
    anyhow::ensure!(
        view.nodes.get(producer) == Some(&NodeStatus::Succeeded),
        "required aggregate review has not passed"
    );
    let evidence = view
        .artifacts
        .get(producer)
        .and_then(|outputs| outputs.get("evidence_ref"))
        .ok_or_else(|| anyhow::anyhow!("missing approved aggregate review evidence"))?;
    let review = review::resolve(store, code, key, execution, cancel.clone(), None)?;
    anyhow::ensure!(
        review.approved() && !cancel.load(Ordering::Acquire),
        "aggregate QA requires current reviewed work"
    );
    let input = if matches!(
        view.nodes[&node.node_id],
        NodeStatus::Succeeded | NodeStatus::Waiting
    ) {
        anyhow::ensure!(
            view.artifacts
                .get(&node.node_id)
                .is_some_and(|fields| fields.contains_key("evidence_ref")
                    || fields.contains_key("qa_findings_ref")),
            "Runtime QA has no recorded result"
        );
        dispatch::checked_input(store, key, execution)?
    } else {
        dispatch::start(store, key, execution, |candidate| {
            candidate.node_id == node.node_id
        })?
    };
    let operation = Uuid::new_v5(
        &execution,
        &serde_json::to_vec(&(
            1_u16,
            graph.digest(),
            &node.node_id,
            evidence,
            &review.head,
            &input.snapshot.content_hash,
        ))?,
    );
    let assignment = Assignment {
        schema_version: 1,
        operation,
        execution,
        project: store.project_id,
        task: key.task_intent,
        feature: input.snapshot.feature_uid,
        node: node.node_id.clone(),
        graph: graph.digest().into(),
        repository: input.git_intent.repository_id.clone(),
        source: input.git_intent.source_sha.clone(),
        head: review.head,
        diff_sha256: review.diff_sha256,
        review_subject: review.subject,
        review_evidence: evidence.clone(),
        validation: review.validation,
        authors: review.authors,
        code_reviewer: (review.reviewer_run, review.reviewer_session),
        plan: input.snapshot.content_hash,
        requirements: input.snapshot.requirements,
        acceptance_criteria: input.snapshot.acceptance_criteria,
    };
    let path = format!(
        "{}/results/{execution}/{}/assignment.json",
        key.directory(),
        node.node_id
    );
    let bytes = serde_json::to_vec(&assignment)?;
    match store.atomic_create(&path, &bytes) {
        Ok(()) => {}
        Err(crate::artifacts::planning_store::StoreError::Io { source, .. })
            if source.kind() == std::io::ErrorKind::AlreadyExists =>
        {
            anyhow::ensure!(
                artifacts::read(store, &path)? == bytes,
                "saved Runtime QA assignment differs from the reviewed revision"
            );
        }
        Err(error) => return Err(error.into()),
    }
    let runtime_store = assignment.runtime_store(store, key)?;
    let runtime = crate::project_runtime::ProjectRuntimeStore::new(&runtime_store);
    let manifest = match runtime.load_manifest()? {
        Some(manifest) => manifest,
        None => {
            let copy = crate::core::implementation::workflow_qa_checkout(
                store,
                code,
                execution,
                &input.git_intent,
                &assignment.head,
                cancel.clone(),
            )?;
            anyhow::ensure!(!cancel.load(Ordering::Acquire), "QA discovery cancelled");
            let context = crate::project_runtime::DiscoveryContext {
                workspace_id: store.project_id.to_string(),
                owning_task_id: assignment.task.to_string(),
                repository_id: assignment.repository.clone(),
                source_sha: assignment.head.clone(),
            };
            runtime.discover_and_save(copy.path(), &context, 0)?
        }
    };
    anyhow::ensure!(
        manifest.workspace_id == assignment.project.to_string()
            && manifest.repository_id == assignment.repository
            && manifest.source_sha == assignment.head
            && manifest
                .candidate_targets
                .iter()
                .all(|t| t.owning_task_id == assignment.task.to_string()),
        "Runtime QA manifest belongs to a different reviewed revision"
    );
    let sha = format!("{:x}", Sha256::digest(&bytes));
    if let Some(recorded) = view
        .artifacts
        .get(&node.node_id)
        .and_then(|a| a.get("qa_assignment_ref"))
    {
        anyhow::ensure!(
            recorded == &sha,
            "QA assignment differs from the workflow journal"
        );
    } else {
        journal.append(ObservedEvent {
            schema_version: 1,
            execution,
            graph_digest: graph.digest().into(),
            sequence: journal.read()?.len() as u64 + 1,
            observed_at: chrono::Utc::now(),
            transition: Transition::RuntimeQaAssigned {
                node: node.node_id.clone(),
                review: evidence.clone(),
                digest: sha,
            },
        })?;
    }
    Ok(assignment)
}

impl Assignment {
    pub(crate) fn runtime_store(
        &self,
        store: &PlanningStore,
        key: DefinitionKey,
    ) -> anyhow::Result<PlanningStore> {
        let dir = store.resolve(Path::new(&format!(
            "{}/results/{}/{}/runtime",
            key.directory(),
            self.execution,
            self.node
        )))?;
        Ok(PlanningStore::new(store.project_id, dir, store.mode))
    }
}

pub(crate) fn load_current(
    store: &PlanningStore,
    key: DefinitionKey,
    execution: Uuid,
    sha: &str,
) -> anyhow::Result<Assignment> {
    let root = crate::core::planning_work::load_one(store, key.task_intent)?;
    anyhow::ensure!(
        root.planning_workflow
            .is_some_and(|b| b.execution == execution && b.stage.configuring_runtime_qa()),
        "workflow is no longer awaiting this QA assignment"
    );
    let definition = StoredDefinition::load_for_execution(store, key)?;
    let events = WorkflowJournal::open(store, key, execution)?.read()?;
    let view =
        ExecutionView::replay(&definition.graph, execution, &events).map_err(anyhow::Error::msg)?;
    let node = definition
        .graph
        .nodes()
        .iter()
        .find(|n| {
            n.arguments.get("capability").and_then(|v| v.as_str()) == Some("qa.execute_required")
        })
        .ok_or_else(|| anyhow::anyhow!("missing Runtime QA producer"))?;
    anyhow::ensure!(
        view.nodes[&node.node_id] == NodeStatus::Running
            && view
                .artifacts
                .get(&node.node_id)
                .and_then(|m| m.get("qa_assignment_ref"))
                .map(String::as_str)
                == Some(sha),
        "QA assignment is no longer current"
    );
    let bytes = artifacts::read(
        store,
        &format!(
            "{}/results/{execution}/{}/assignment.json",
            key.directory(),
            node.node_id
        ),
    )?;
    anyhow::ensure!(
        format!("{:x}", Sha256::digest(&bytes)) == sha,
        "QA assignment evidence changed"
    );
    let result: Assignment = serde_json::from_slice(&bytes)?;
    anyhow::ensure!(
        result.schema_version == 1
            && result.task == key.task_intent
            && result.project == store.project_id
            && result.node == node.node_id
            && result.execution == execution
            && result.graph == definition.graph.digest(),
        "invalid QA assignment identity"
    );
    Ok(result)
}
