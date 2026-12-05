use super::*;
use std::collections::BTreeMap;

#[derive(serde::Deserialize)]
pub struct GroupMember {
    pub planning_uid: String,
    pub title: String,
    pub parent: Option<String>,
    pub dependencies: Vec<String>,
}

pub fn members(
    store: &PlanningStore,
    key: DefinitionKey,
    execution: Uuid,
    id: &str,
    digest: &str,
) -> anyhow::Result<BTreeMap<String, GroupMember>> {
    let definition = StoredDefinition::load(store, key)?;
    let graph = &definition.graph;
    let events = WorkflowJournal::open(store, key, execution)?.read()?;
    let view = ExecutionView::replay(graph, execution, &events).map_err(anyhow::Error::msg)?;
    anyhow::ensure!(
        view.expanded_groups.get(id).map(String::as_str) == Some(digest),
        "group expansion is not recorded"
    );
    read_members(store, key, execution, id, digest, &definition)
}

fn read_members(
    store: &PlanningStore,
    key: DefinitionKey,
    execution: Uuid,
    id: &str,
    digest: &str,
    definition: &StoredDefinition,
) -> anyhow::Result<BTreeMap<String, GroupMember>> {
    let source = definition
        .graph
        .nodes()
        .iter()
        .find(|n| n.node_id == id && n.node_type == NodeType::TaskGroup)
        .and_then(|n| n.arguments["task_source"]["node"].as_str())
        .ok_or_else(|| anyhow::anyhow!("unknown group task source"))?;
    let path = format!(
        "{}/results/{execution}/{source}/task_graph_ref.json",
        key.directory()
    );
    let bytes = artifacts::read(store, &path)?;
    anyhow::ensure!(
        format!("{:x}", Sha256::digest(&bytes)) == digest,
        "recorded group membership changed"
    );
    #[derive(serde::Deserialize)]
    struct Batch {
        tasks: BTreeMap<String, GroupMember>,
    }
    Ok(serde_json::from_slice::<Batch>(&bytes)?.tasks)
}

/// Only dependency edges from the running execution's pinned expansion can
/// release a sibling before aggregate publication. Dispatch rechecks the head.
pub(crate) fn reviewed_dependencies(
    store: &PlanningStore,
    root: Uuid,
    execution: Uuid,
) -> anyhow::Result<std::collections::BTreeSet<(String, String)>> {
    let work = crate::core::planning_work::load_one(store, root)?;
    let binding = work
        .planning_workflow
        .ok_or_else(|| anyhow::anyhow!("missing parent workflow"))?;
    let (key, active_execution) = binding.phase_run(root, SourceFile::Implementation);
    anyhow::ensure!(execution == active_execution, "workflow execution changed");
    let definition = StoredDefinition::load(store, key)?;
    let events = WorkflowJournal::open(store, key, execution)?.read()?;
    let view =
        ExecutionView::replay(&definition.graph, execution, &events).map_err(anyhow::Error::msg)?;
    let mut ready = std::collections::BTreeSet::new();
    for (node, digest) in &view.expanded_groups {
        if view.nodes[node] != NodeStatus::Running {
            continue;
        }
        let roster = read_members(store, key, execution, node, digest, &definition)?;
        for task in roster.values() {
            for uid in &task.dependencies {
                let dependency = roster
                    .get(uid)
                    .ok_or_else(|| anyhow::anyhow!("prerequisite is outside the expanded group"))?;
                if super::slot::verified_head(&view, node, Uuid::parse_str(uid)?).is_some() {
                    ready.insert((task.planning_uid.clone(), dependency.planning_uid.clone()));
                }
            }
        }
    }
    Ok(ready)
}

#[cfg(target_os = "linux")]
pub(super) fn record(
    store: &PlanningStore,
    key: DefinitionKey,
    execution: Uuid,
) -> anyhow::Result<()> {
    let definition = StoredDefinition::load(store, key)?;
    let graph = &definition.graph;
    let node = graph
        .nodes()
        .iter()
        .find(|n| n.node_type == NodeType::TaskGroup)
        .ok_or_else(|| anyhow::anyhow!("missing task group"))?;
    let journal = WorkflowJournal::open(store, key, execution)?;
    let events = journal.read()?;
    let view = ExecutionView::replay(graph, execution, &events).map_err(anyhow::Error::msg)?;
    let source = node.arguments["task_source"]["node"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("missing group task source"))?;
    let digest = view
        .artifacts
        .get(source)
        .and_then(|m| m.get("task_graph_ref"))
        .ok_or_else(|| anyhow::anyhow!("missing group input"))?;
    if view.expanded_groups.get(&node.node_id) != Some(digest) {
        journal.append(ObservedEvent {
            schema_version: 1,
            execution,
            graph_digest: graph.digest().into(),
            sequence: events.len() as u64 + 1,
            observed_at: chrono::Utc::now(),
            transition: Transition::TaskGroupExpanded {
                node: node.node_id.clone(),
                digest: digest.clone(),
            },
        })?;
    }
    Ok(())
}
