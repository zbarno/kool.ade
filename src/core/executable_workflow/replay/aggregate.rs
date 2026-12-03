use super::*;

impl ExecutionView {
    pub(super) fn aggregate(
        &mut self,
        graph: &PlannedGraph,
        transition: &Transition,
    ) -> Result<(), String> {
        use Transition::*;
        match transition {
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
            SpecificationReconciled {
                node,
                qa,
                digest: sha,
                sequence,
                synchronized,
            } => {
                let producer = graph
                    .nodes()
                    .iter()
                    .find(|n| {
                        n.node_id == *node
                            && n.arguments
                                .get("capability")
                                .and_then(|value| value.as_str())
                                == Some("specification.reconcile")
                    })
                    .and_then(|n| n.arguments["inputs"]["qa_evidence"]["node"].as_str());
                if *sequence == 0
                    || !digest(sha)
                    || producer.and_then(|n| self.artifacts.get(n)?.get("evidence_ref")) != Some(qa)
                {
                    return Err("specification reconciliation requires a passing report from the selected QA activity".into());
                }
                if self
                    .reconciliation_sequences
                    .get(node)
                    .is_some_and(|previous| sequence <= previous)
                {
                    return Err(
                        "specification reconciliation requires a newer native revision".into(),
                    );
                }
                let prior = *self.nodes.get(node).ok_or("unknown reconciliation node")?;
                if prior != NodeStatus::Running && prior != NodeStatus::Waiting {
                    return Err("reconciliation node is not active".into());
                }
                self.advance(
                    node,
                    prior,
                    if *synchronized {
                        NodeStatus::Succeeded
                    } else {
                        NodeStatus::Waiting
                    },
                )?;
                self.reconciliation_sequences
                    .insert(node.clone(), *sequence);
                let outputs = self.artifacts.entry(node.clone()).or_default();
                outputs.remove("spec_findings_ref");
                outputs.insert(
                    if *synchronized {
                        "result_ref"
                    } else {
                        "spec_findings_ref"
                    }
                    .into(),
                    sha.clone(),
                );
            }
            RuntimeQaReported {
                node,
                request,
                digest: sha,
                outcome,
            } => {
                if !digest(sha)
                    || self
                        .artifacts
                        .get(node)
                        .and_then(|fields| fields.get("runtime_request_ref"))
                        != Some(request)
                {
                    return Err("QA report requires the exact recorded runtime request".into());
                }
                let passed = *outcome == crate::runtime_qa::QaOutcome::Pass;
                self.advance(
                    node,
                    NodeStatus::Running,
                    if passed {
                        NodeStatus::Succeeded
                    } else {
                        NodeStatus::Waiting
                    },
                )?;
                let field = if passed {
                    "evidence_ref"
                } else {
                    "qa_findings_ref"
                };
                self.artifacts
                    .entry(node.clone())
                    .or_default()
                    .insert(field.into(), sha.clone());
            }
            RuntimeArtifactsVerified {
                request,
                node,
                assignment,
                digest: sha,
            } => {
                let fields = self
                    .artifacts
                    .get_mut(node)
                    .ok_or("missing QA assignment")?;
                if !digest(sha)
                    || !digest(request)
                    || self.nodes.get(node) != Some(&NodeStatus::Running)
                    || fields.get("qa_assignment_ref") != Some(assignment)
                    || fields.contains_key("runtime_artifacts_ref")
                {
                    return Err("runtime artifacts require their current QA assignment".into());
                }
                fields.insert("runtime_artifacts_ref".into(), sha.clone());
                fields.insert("runtime_request_ref".into(), request.clone());
            }
            RuntimeQaAssigned {
                node,
                review,
                digest: sha,
            } => {
                let source = graph
                    .nodes()
                    .iter()
                    .find(|n| {
                        n.node_id == *node
                            && n.arguments.get("capability").and_then(|v| v.as_str())
                                == Some("qa.execute_required")
                    })
                    .and_then(|n| n.arguments["inputs"]["review"]["node"].as_str());
                if !digest(sha)
                    || self.nodes.get(node) != Some(&NodeStatus::Running)
                    || source.and_then(|id| self.artifacts.get(id)?.get("evidence_ref"))
                        != Some(review)
                    || self
                        .artifacts
                        .get(node)
                        .is_some_and(|a| a.contains_key("qa_assignment_ref"))
                {
                    return Err("QA assignment requires the exact approved aggregate review".into());
                }
                self.artifacts
                    .entry(node.clone())
                    .or_default()
                    .insert("qa_assignment_ref".into(), sha.clone());
            }
            IntegrationReviewed {
                node,
                subject,
                digest: sha,
                approved,
            } => {
                let upstream = graph
                    .nodes()
                    .iter()
                    .find(|n| n.node_id == *node && n.node_type == NodeType::ReviewLoop)
                    .and_then(|n| n.arguments["subject"]["node"].as_str());
                if !digest(sha)
                    || upstream.and_then(|id| self.artifacts.get(id)?.get("validated_work_ref"))
                        != Some(subject)
                {
                    return Err("review result has no matching validated subject".into());
                }
                let target = if *approved {
                    NodeStatus::Succeeded
                } else {
                    NodeStatus::Waiting
                };
                self.advance(node, NodeStatus::Running, target)?;
                let output = if *approved {
                    "evidence_ref"
                } else {
                    "review_findings_ref"
                };
                self.artifacts
                    .entry(node.clone())
                    .or_default()
                    .insert(output.into(), sha.clone());
            }
            ValidationChecked {
                node,
                subject,
                digest: sha,
                passed,
            } => {
                let upstream = graph
                    .nodes()
                    .iter()
                    .find(|n| n.node_id == *node && n.node_type == NodeType::RepairLoop)
                    .and_then(|n| n.arguments["subject"]["node"].as_str());
                if !digest(sha)
                    || upstream.and_then(|id| self.artifacts.get(id)?.get("merged_work_ref"))
                        != Some(subject)
                {
                    return Err("validation result has no matching integrated subject".into());
                }
                let target = if *passed {
                    NodeStatus::Succeeded
                } else {
                    NodeStatus::Waiting
                };
                self.advance(node, NodeStatus::Running, target)?;
                let output = if *passed {
                    "validated_work_ref"
                } else {
                    "failed_validation_ref"
                };
                self.artifacts
                    .entry(node.clone())
                    .or_default()
                    .insert(output.into(), sha.clone());
            }
            GroupIntegrated {
                node,
                batch,
                digest: sha,
            } => {
                if !digest(sha)
                    || self.expanded_groups.get(node) != Some(batch)
                    || !self.child_attempts.keys().any(|(group, _)| group == node)
                    || self.child_attempts.iter().any(|((group, _), child)| {
                        group == node && !matches!(child.state, ChildState::Verified(_))
                    })
                {
                    return Err(
                        "group integration requires reviewed children in its expanded batch".into(),
                    );
                }
                self.advance(node, NodeStatus::Running, NodeStatus::Succeeded)?;
                self.artifacts
                    .entry(node.clone())
                    .or_default()
                    .insert("merged_work_ref".into(), sha.clone());
            }
            _ => return Err("unexpected aggregate transition".into()),
        }
        Ok(())
    }
}
