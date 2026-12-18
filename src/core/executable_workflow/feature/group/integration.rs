//! Close the expanded group only after independently reviewed children have a local integration commit.
use super::*;
use crate::core::executable_workflow::ChildState;
use std::collections::BTreeMap;
use std::sync::Arc;

pub(crate) fn integrate(
    store: &PlanningStore,
    code: &Path,
    key: DefinitionKey,
    execution: Uuid,
    cancel: Arc<AtomicBool>,
) -> anyhow::Result<bool> {
    let definition = StoredDefinition::load_for_execution(store, key)?;
    let graph = &definition.graph;
    let journal = WorkflowJournal::open(store, key, execution)?;
    let _lock = super::lock_children(store, key, execution)?;
    let events = journal.read()?;
    let view = ExecutionView::replay(graph, execution, &events).map_err(anyhow::Error::msg)?;
    let (group, digest) = view
        .expanded_groups
        .iter()
        .next()
        .ok_or_else(|| anyhow::anyhow!("no expanded implementation group"))?;
    let input = implementation_input(store, key, execution)?;
    anyhow::ensure!(
        store.read(format!("{}/approved-input.json", key.directory()))?
            == serde_json::to_vec(&input)?,
        "implementation authority changed"
    );
    let roster = members(store, key, execution, group, digest)?;
    let Some(heads) = verified_heads(&view, group, &roster)? else {
        return Ok(false);
    };
    let (_, commit) = crate::core::implementation::integrate_workflow_heads(
        store,
        code,
        execution,
        &input.git_intent,
        &heads,
        cancel,
    )?;
    anyhow::ensure!(
        implementation_input(store, key, execution)? == input,
        "authority changed during local integration"
    );
    let bytes = serde_json::to_vec(
        &serde_json::json!({"schema_version":1, "execution":execution,"node":group,"graph":graph.digest(),"task_graph":digest,"plan":input.snapshot.content_hash,"intent":input.git_intent.approval_revision,"base":input.git_intent.source_sha,"heads":heads,"commit":commit}),
    )?;
    let sha = format!("{:x}", Sha256::digest(&bytes));
    let path = format!(
        "{}/results/{execution}/{group}/merged_work_ref.json",
        key.directory()
    );
    match store.atomic_create(&path, &bytes) {
        Ok(()) => {}
        Err(crate::artifacts::planning_store::StoreError::Io { source, .. })
            if source.kind() == io::ErrorKind::AlreadyExists =>
        {
            anyhow::ensure!(
                store.read(&path)? == bytes,
                "reviewed integration changed after recording"
            );
        }
        Err(error) => return Err(error.into()),
    }
    if view.nodes[group] != NodeStatus::Succeeded {
        journal.append(ObservedEvent {
            schema_version: 1,
            execution,
            graph_digest: graph.digest().to_owned(),
            sequence: events.len() as u64 + 1,
            observed_at: chrono::Utc::now(),
            transition: Transition::GroupIntegrated {
                node: group.clone(),
                batch: digest.clone(),
                digest: sha,
            },
        })?;
    } else {
        anyhow::ensure!(
            view.artifacts[group]["merged_work_ref"] == sha,
            "integrated work differs from journal"
        );
    }
    Ok(true)
}

pub(super) fn verified_heads<T>(
    view: &ExecutionView,
    group: &str,
    roster: &BTreeMap<String, T>,
) -> anyhow::Result<Option<BTreeMap<String, String>>> {
    let mut heads = BTreeMap::new();
    for uid in roster.keys() {
        let Some(child) = view
            .child_attempts
            .get(&(group.to_owned(), Uuid::parse_str(uid)?))
        else {
            return Ok(None);
        };
        let ChildState::Verified(head) = &child.state else {
            return Ok(None);
        };
        heads.insert(uid.clone(), head.clone());
    }
    Ok(Some(heads))
}
