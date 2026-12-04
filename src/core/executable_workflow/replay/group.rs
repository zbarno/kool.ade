use super::*;

#[derive(Debug, Eq, PartialEq)]
pub enum ChildState {
    Running,
    Verified(String),
    Stopped,
}

#[derive(Debug, Eq, PartialEq)]
pub struct ChildExecution {
    pub attempt: Uuid,
    pub state: ChildState,
}

impl ExecutionView {
    pub(super) fn start_child(
        &mut self,
        node: &str,
        task: Uuid,
        attempt: Uuid,
    ) -> Result<(), String> {
        let key = (node.to_owned(), task);
        if task.is_nil()
            || attempt.is_nil()
            || !self.expanded_groups.contains_key(node)
            || self.nodes.get(node) != Some(&NodeStatus::Running)
            || self.child_attempts.get(&key).is_some_and(|previous| {
                previous.state == ChildState::Running || previous.attempt == attempt
            })
        {
            return Err(
                "child start requires an expanded active group and a closed prior attempt".into(),
            );
        }
        self.child_attempts.insert(
            key,
            ChildExecution {
                attempt,
                state: ChildState::Running,
            },
        );
        Ok(())
    }

    pub(super) fn finish_child(
        &mut self,
        node: &str,
        task: Uuid,
        attempt: Uuid,
        head: Option<&str>,
    ) -> Result<(), String> {
        let child = self
            .child_attempts
            .get_mut(&(node.to_owned(), task))
            .ok_or("unknown child attempt")?;
        if child.attempt != attempt || child.state != ChildState::Running {
            return Err("child finish does not identify a live attempt".into());
        }
        child.state = match head {
            Some(s) if matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_hexdigit()) => {
                ChildState::Verified(s.to_owned())
            }
            Some(_) => return Err("invalid verified child revision".into()),
            None => ChildState::Stopped,
        };
        Ok(())
    }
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
