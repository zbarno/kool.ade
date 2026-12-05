//! Delegate task decomposition to the native generation card only while its
//! graph activity is running and the exact approved input is still current.
mod batch;
use super::*;
use crate::core::lifecycle::PlanSnapshotV1;
pub use batch::observe;

pub fn start(store: &PlanningStore, key: DefinitionKey, execution: Uuid) -> anyhow::Result<String> {
    Ok(super::dispatch::start(store, key, execution, |n| {
        n.arguments.get("capability").and_then(|v| v.as_str()) == Some("implementation.decompose")
    })?
    .snapshot
    .feature_id)
}

pub(crate) fn authorized(store: &PlanningStore, snapshot: &PlanSnapshotV1) -> bool {
    assignment(store, snapshot).is_ok()
}

fn assignment(
    store: &PlanningStore,
    snapshot: &PlanSnapshotV1,
) -> anyhow::Result<Option<(DefinitionKey, Uuid, GitIntentV1)>> {
    let Some(reference) = snapshot.original_goal_ref.strip_prefix("task_intent:") else {
        return Ok(None);
    };
    let task_intent = Uuid::parse_str(
        reference
            .strip_suffix("#original_goal")
            .ok_or_else(|| anyhow::anyhow!("invalid task goal reference"))?,
    )?;
    let root = crate::core::planning_work::load_one(store, task_intent)?;
    let binding = root
        .planning_workflow
        .ok_or_else(|| anyhow::anyhow!("missing graph binding"))?;
    anyhow::ensure!(
        binding.stage == super::super::PlanningStage::Decomposing,
        "graph has not delegated task generation"
    );
    let key = DefinitionKey {
        task_intent,
        phase: SourceFile::Implementation,
        version: std::num::NonZeroU32::MIN,
    };
    let current = implementation_input(store, key, binding.execution)?;
    anyhow::ensure!(
        current.snapshot == *snapshot
            && store.read(format!("{}/approved-input.json", key.directory()))?
                == serde_json::to_vec(&current)?,
        "task decomposition assignment changed"
    );
    let definition = StoredDefinition::load_for_execution(store, key)?;
    let events = WorkflowJournal::open(store, key, binding.execution)?.read()?;
    let view = ExecutionView::replay(&definition.graph, binding.execution, &events)
        .map_err(anyhow::Error::msg)?;
    anyhow::ensure!(
        definition.graph.nodes().iter().any(|n| {
            n.arguments
                .get("capability")
                .and_then(|value| value.as_str())
                == Some("implementation.decompose")
                && view.nodes[&n.node_id] == NodeStatus::Running
        }),
        "task decomposition activity is not running"
    );
    Ok(Some((key, binding.execution, current.git_intent)))
}

/// Recheck the authority at the durable task-batch write as well as at dispatch.
pub(crate) fn published_input(
    state: &crate::core::state::PlannerState,
    snapshot: &PlanSnapshotV1,
    markdown: &str,
) -> anyhow::Result<Option<crate::core::published_specs::PublishedDocument>> {
    use crate::core::published_specs::{PublishedSpecReader, feature_document_path};
    let Some((_, _, intent)) = assignment(&state.planning_store, snapshot)? else {
        return Ok(None);
    };
    let intents = state.workflow.feature_git_intents.get(&snapshot.feature_id);
    anyhow::ensure!(
        intents
            .is_some_and(|map| map.len() == 1 && map.get(&intent.repository_id) == Some(&intent)),
        "task generation Git assignment differs from the approved workflow"
    );
    let pin = state
        .published_spec_pin
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("missing published specification pin"))?;
    let reader = PublishedSpecReader::for_primary_repository(&state.repo_root)?;
    reader.ensure_local_ref_unchanged(pin)?;
    let document = reader.read(pin, &feature_document_path(&snapshot.feature_uid))?;
    anyhow::ensure!(
        document.content == markdown,
        "published specification differs from the reviewed feature"
    );
    Ok(Some(document))
}
