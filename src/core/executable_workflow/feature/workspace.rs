use super::*;
use crate::artifacts::planning_store::StoreError;
use sha2::{Digest, Sha256};
use std::{path::Path, sync::Arc};

pub fn prepare_workspace(
    store: &PlanningStore,
    code_root: &Path,
    key: DefinitionKey,
    execution: Uuid,
    cancel: Arc<AtomicBool>,
) -> anyhow::Result<()> {
    let current = implementation_input(store, key, execution)?;
    let sealed = store.read(format!("{}/approved-input.json", key.directory()))?;
    anyhow::ensure!(
        serde_json::to_vec(&current)? == sealed,
        "implementation handoff changed"
    );
    let definition = StoredDefinition::load(store, key)?;
    let graph = &definition.graph;
    graph
        .validate_phase_contract(key.phase)
        .map_err(anyhow::Error::msg)?;
    let node = graph
        .nodes()
        .iter()
        .find(|n| {
            n.arguments.get("capability").and_then(|c| c.as_str()) == Some("workspace.prepare")
        })
        .ok_or_else(|| anyhow::anyhow!("implementation workflow is missing its workspace"))?;
    let journal = WorkflowJournal::open(store, key, execution)?;
    let events = journal.read()?;
    let view = ExecutionView::replay(graph, execution, &events).map_err(anyhow::Error::msg)?;
    let mut next_sequence = events.len() as u64 + 1;
    let mut append = |transition| -> anyhow::Result<()> {
        anyhow::ensure!(
            !cancel.load(Ordering::Acquire),
            "workflow preparation was cancelled"
        );
        let event = ObservedEvent {
            schema_version: 1,
            execution,
            graph_digest: graph.digest().into(),
            sequence: next_sequence,
            observed_at: chrono::Utc::now(),
            transition,
        };
        journal.append(event)?;
        next_sequence += 1;
        Ok(())
    };
    if !view.active && !view.completed {
        append(Transition::Activated)?;
    }
    if view.nodes[&node.node_id] == NodeStatus::Pending {
        append(Transition::Started {
            node: node.node_id.clone(),
        })?;
    }
    let (checkout, branch) = crate::core::implementation::prepare_workflow_clone(
        store,
        code_root,
        execution,
        &current.git_intent,
        cancel.clone(),
    )?;
    let record = serde_json::json!({"schema_version":1,"project":store.project_id,"task":key.task_intent,"execution":execution,"graph":graph.digest(),"node":node.node_id,
        "plan":current.snapshot.content_hash,"git_intent":current.git_intent.approval_revision,"source_sha":current.git_intent.source_sha,"branch":branch,"allocation":checkout.file_name().and_then(|p|p.to_str()).ok_or_else(||anyhow::anyhow!("invalid workspace allocation"))?});
    let bytes = serde_json::to_vec(&record)?;
    let digest = format!("{:x}", Sha256::digest(&bytes));
    let path = format!(
        "{}/results/{execution}/{}/workspace_ref.json",
        key.directory(),
        node.node_id
    );
    if let Some(recorded) = view
        .artifacts
        .get(&node.node_id)
        .and_then(|outputs| outputs.get("workspace_ref"))
    {
        anyhow::ensure!(
            recorded == &digest && store.read(&path)? == bytes,
            "prepared workspace disagrees with its history"
        );
        return Ok(());
    }
    anyhow::ensure!(
        implementation_input(store, key, execution)? == current,
        "plan authorization changed while preparing workspace"
    );
    match store.atomic_create(&path, &bytes) {
        Ok(()) => {}
        Err(StoreError::Io { source, .. })
            if source.kind() == std::io::ErrorKind::AlreadyExists =>
        {
            anyhow::ensure!(store.read(path)? == bytes, "workspace evidence changed")
        }
        Err(error) => return Err(error.into()),
    }
    append(Transition::WorkspacePrepared {
        node: node.node_id.clone(),
        digest,
    })?;
    Ok(())
}
