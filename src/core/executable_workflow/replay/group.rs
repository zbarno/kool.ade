use super::*;

impl ExecutionView {
    pub(super) fn expand_group(
        &mut self,
        graph: &PlannedGraph,
        id: &str,
        sha: &str,
    ) -> Result<(), String> {
        let group = graph
            .nodes()
            .iter()
            .find(|n| n.node_id == id && n.node_type == NodeType::TaskGroup)
            .ok_or("missing task group")?;
        let source = group
            .arguments
            .get("task_source")
            .and_then(|v| v["node"].as_str())
            .ok_or("missing group task source")?;
        if graph.template() != "feature-implementation-v1"
            || self.nodes[id] != NodeStatus::Running
            || self
                .artifacts
                .get(source)
                .and_then(|m| m.get("task_graph_ref"))
                .map(String::as_str)
                != Some(sha)
            || self.expanded_groups.contains_key(id)
        {
            return Err(
                "group expansion must identify its completed task graph exactly once".into(),
            );
        }
        self.expanded_groups.insert(id.to_owned(), sha.to_owned());
        Ok(())
    }
}
