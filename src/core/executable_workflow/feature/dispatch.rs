//! Start an implementation node only after all of its graph dependencies succeed.
use super::*;

pub(crate) fn checked_input(
    store: &PlanningStore,
    key: DefinitionKey,
    execution: Uuid,
) -> anyhow::Result<ImplementationInput> {
    let input = implementation_input(store, key, execution)?;
    anyhow::ensure!(
        store.read(format!("{}/approved-input.json", key.directory()))?
            == serde_json::to_vec(&input)?,
        "approved implementation input changed"
    );
    Ok(input)
}

pub(super) fn start(
    store: &PlanningStore,
    key: DefinitionKey,
    execution: Uuid,
    select: impl Fn(&Node) -> bool,
) -> anyhow::Result<ImplementationInput> {
    let input = checked_input(store, key, execution)?;
    let definition = StoredDefinition::load_for_execution(store, key)?;
    let graph = &definition.graph;
    let mut matching = graph.nodes().iter().filter(|n| select(n));
    let node = matching
        .next()
        .ok_or_else(|| anyhow::anyhow!("implementation node missing"))?;
    anyhow::ensure!(matching.next().is_none(), "ambiguous implementation node");
    let journal = WorkflowJournal::open(store, key, execution)?;
    let events = journal.read()?;
    let view = ExecutionView::replay(graph, execution, &events).map_err(anyhow::Error::msg)?;
    anyhow::ensure!(
        view.control.allows_dispatch(),
        "workflow dispatch is suspended"
    );
    if view.nodes[&node.node_id] == NodeStatus::Pending {
        let mut seq = events.len() as u64;
        let mut record = |transition| {
            seq += 1;
            journal.append(ObservedEvent {
                schema_version: 1,
                execution,
                graph_digest: graph.digest().into(),
                sequence: seq,
                observed_at: chrono::Utc::now(),
                transition,
            })
        };
        for edge in graph
            .edges()
            .iter()
            .filter(|e| e.to == node.node_id && !view.traversed.contains(&e.edge_id))
        {
            record(Transition::Traversed {
                edge: edge.edge_id.clone(),
            })?;
        }
        record(Transition::Started {
            node: node.node_id.clone(),
        })?;
    } else {
        anyhow::ensure!(
            view.nodes[&node.node_id] == NodeStatus::Running,
            "implementation node is no longer active"
        );
    }
    Ok(input)
}
