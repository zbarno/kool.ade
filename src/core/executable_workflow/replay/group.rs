use super::*;

#[derive(Debug, Eq, PartialEq)]
pub enum ChildState {
    Running,
    Verified(String),
    Stopped,
    RemoteRecovery {
        execution: Uuid,
        observed: Option<crate::execution::contract::ExecutionLifecycleV1>,
    },
    RetryReady {
        execution: Uuid,
        observed: crate::execution::contract::ExecutionLifecycleV1,
        proof_digest: String,
    },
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
                matches!(
                    previous.state,
                    ChildState::Running | ChildState::RemoteRecovery { .. }
                ) || previous.attempt == attempt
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
    pub(super) fn observe_child_recovery(
        &mut self,
        node: &str,
        task: Uuid,
        attempt: Uuid,
        execution: Uuid,
        observed: Option<crate::execution::contract::ExecutionLifecycleV1>,
    ) -> Result<(), String> {
        let child = self
            .child_attempts
            .get_mut(&(node.to_owned(), task))
            .ok_or("unknown child for remote recovery")?;
        if child.attempt != attempt
            || execution.is_nil()
            || matches!(child.state, ChildState::Verified(_))
            || matches!(child.state, ChildState::RetryReady { .. })
            || matches!(child.state, ChildState::RemoteRecovery { execution: prior, .. } if prior != execution)
        {
            return Err("remote recovery does not identify the unresolved child attempt".into());
        }
        let observed = match &child.state {
            ChildState::RemoteRecovery {
                observed: Some(previous),
                ..
            } => {
                if previous.terminal() && observed.is_some_and(|state| state != *previous) {
                    return Err("remote recovery contradicts the prior terminal state".into());
                }
                observed.or(Some(*previous))
            }
            _ => observed,
        };
        child.state = ChildState::RemoteRecovery {
            execution,
            observed,
        };
        Ok(())
    }

    pub(super) fn resolve_child_recovery(
        &mut self,
        node: &str,
        task: Uuid,
        attempt: Uuid,
        execution: Uuid,
        state: crate::execution::contract::ExecutionLifecycleV1,
        proof_digest: &str,
    ) -> Result<(), String> {
        let child = self
            .child_attempts
            .get_mut(&(node.to_owned(), task))
            .ok_or("unknown child for remote recovery resolution")?;
        if child.attempt != attempt
            || execution.is_nil()
            || self.control != RunControl::Running
            || state != crate::execution::contract::ExecutionLifecycleV1::Failed
            || !crate::execution::remote::protocol::valid_sha256(proof_digest)
        {
            return Err("remote recovery resolution does not match a failed attempt".into());
        }
        match &child.state {
            ChildState::RemoteRecovery {
                execution: prior,
                observed: Some(observed),
            } if *prior == execution && *observed == state => {
                child.state = ChildState::RetryReady {
                    execution,
                    observed: state,
                    proof_digest: proof_digest.to_owned(),
                };
            }
            ChildState::RetryReady {
                execution: prior,
                observed,
                proof_digest: prior_digest,
            } if *prior == execution && *observed == state && prior_digest == proof_digest => {}
            _ => return Err("remote recovery resolution lacks matching terminal evidence".into()),
        }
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
