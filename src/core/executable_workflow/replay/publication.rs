use super::*;

impl PlannedGraph {
    pub(crate) fn publication_work_item(&self, execution: Uuid, node: &str) -> Uuid {
        Uuid::new_v5(
            &execution,
            format!("workflow-pr/{}/{node}", self.digest()).as_bytes(),
        )
    }
}

impl ExecutionView {
    pub(super) fn publication(
        &mut self,
        graph: &PlannedGraph,
        execution: Uuid,
        transition: &Transition,
    ) -> Result<(), String> {
        use Transition::*;
        match transition {
            PullRequestOpened {
                node,
                receipt,
                preview,
                result,
            } => {
                if !digest(result)
                    || self.waiting_for.get(node) != Some(preview)
                    || self
                        .artifacts
                        .get(node)
                        .and_then(|a| a.get("publication_authorization"))
                        != Some(receipt)
                {
                    return Err("hosted PR observation lacks the exact publication approval".into());
                }
                self.advance(node, NodeStatus::Waiting, NodeStatus::Succeeded)?;
                self.waiting_for.remove(node);
                self.artifacts
                    .entry(node.clone())
                    .or_default()
                    .insert("pull_request_ref".into(), result.clone());
            }
            HostedChecksObserved {
                node,
                publication,
                digest: sha,
            } => {
                let publisher = graph
                    .nodes()
                    .iter()
                    .find(|n| {
                        n.node_id == *node
                            && n.arguments.get("capability").and_then(|v| v.as_str())
                                == Some("github.observe_checks")
                    })
                    .and_then(|n| n.arguments["inputs"]["pr"]["node"].as_str());
                if !digest(sha)
                    || publisher.and_then(|id| self.artifacts.get(id)?.get("pull_request_ref"))
                        != Some(publication)
                {
                    return Err("hosted checks require the exact recorded publication".into());
                }
                self.advance(node, NodeStatus::Running, NodeStatus::Succeeded)?;
                self.artifacts
                    .entry(node.clone())
                    .or_default()
                    .insert("hosted_checks_ref".into(), sha.clone());
            }
            PublicationAuthorized {
                node,
                preview,
                scope,
                receipt,
            } => {
                let Some(outputs) = self.artifacts.get_mut(node) else {
                    return Err("publication approval has no prepared proposal".into());
                };
                let item = graph.publication_work_item(execution, node);
                if self.nodes.get(node) != Some(&NodeStatus::Waiting)
                    || self.waiting_for.get(node) != Some(preview)
                    || outputs.get("publication_input") != Some(preview)
                    || outputs.contains_key("publication_authorization")
                    || !receipt.approves_pull_request(&item.to_string(), Some(scope))
                {
                    return Err("publication approval differs from the waiting proposal".into());
                }
                outputs.insert(
                    "publication_authorization".into(),
                    receipt.receipt_uid.clone(),
                );
            }
            PublicationPrepared {
                node,
                subject,
                reconciliation,
            } => {
                let predecessor = graph
                    .nodes()
                    .iter()
                    .find(|n| {
                        n.node_id == *node
                            && n.arguments.get("capability").and_then(|v| v.as_str())
                                == Some("github.publish_pr_if_authorized")
                    })
                    .and_then(|n| n.arguments["inputs"]["reconciliation"]["node"].as_str());
                if !digest(subject)
                    || predecessor.and_then(|id| self.artifacts.get(id)?.get("result_ref"))
                        != Some(reconciliation)
                {
                    return Err(
                        "publication preparation requires synchronized specification evidence"
                            .into(),
                    );
                }
                self.advance(node, NodeStatus::Running, NodeStatus::Waiting)?;
                self.waiting_for.insert(node.clone(), subject.clone());
                self.artifacts
                    .entry(node.clone())
                    .or_default()
                    .insert("publication_input".into(), subject.clone());
            }
            _ => return Err("unexpected publication transition".into()),
        }
        Ok(())
    }
}
