use super::*;

impl ExecutionView {
    pub(super) fn aggregate(
        &mut self,
        graph: &PlannedGraph,
        transition: &Transition,
    ) -> Result<(), String> {
        use Transition::*;
        match transition {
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
            RuntimeQaRetryPrepared {
                node,
                prior_report,
                request,
            } => {
                use crate::runtime_qa::QaOutcome::{Incomplete, InfrastructureBlocked};
                let outputs = self
                    .artifacts
                    .get(node)
                    .ok_or("missing QA evidence for retry")?;
                if !digest(request)
                    || self.runtime_qa_retried.contains(node)
                    || !matches!(
                        self.runtime_qa_outcomes.get(node),
                        Some(Incomplete | InfrastructureBlocked)
                    )
                    || outputs.get("qa_findings_ref") != Some(prior_report)
                    || outputs
                        .get("runtime_request_ref")
                        .is_none_or(|prior| prior == request)
                {
                    return Err("Runtime QA retry requires its exact retryable prior report and a fresh request".into());
                }
                self.advance(node, NodeStatus::Waiting, NodeStatus::Running)?;
                let outputs = self
                    .artifacts
                    .get_mut(node)
                    .ok_or("missing QA evidence for retry")?;
                outputs.remove("qa_findings_ref");
                outputs.insert("runtime_request_ref".into(), request.clone());
                self.runtime_qa_retried.insert(node.clone());
                self.runtime_qa_outcomes.remove(node);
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
                self.runtime_qa_outcomes.insert(node.clone(), *outcome);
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
            ValidationRepairApplied {
                node,
                failed,
                candidate,
                next_attempt,
            } => {
                let limit = graph
                    .nodes()
                    .iter()
                    .find(|n| n.node_id == *node && n.node_type == NodeType::RepairLoop)
                    .and_then(|n| n.arguments["max_attempts"].as_u64())
                    .ok_or("missing repair recipe")?;
                let next = self.validation_retries.get(node).copied().unwrap_or(0) + 2;
                if !digest(candidate)
                    || *next_attempt != next
                    || next as u64 > limit
                    || self
                        .artifacts
                        .get(node)
                        .and_then(|a| a.get("failed_validation_ref"))
                        != Some(failed)
                    || self
                        .artifacts
                        .get(node)
                        .is_some_and(|a| a.contains_key("unknown_validation_ref"))
                {
                    return Err("repair does not continue the active failed validation".into());
                }
                self.advance(node, NodeStatus::Waiting, NodeStatus::Running)?;
                self.validation_retries.insert(node.clone(), next - 1);
                let outputs = self.artifacts.entry(node.clone()).or_default();
                outputs.remove("failed_validation_ref");
                outputs.insert("repair_candidate_ref".into(), candidate.clone());
            }
            ValidationChecked {
                node,
                subject,
                digest: sha,
                ..
            }
            | ValidationOutcomeUnknown {
                node,
                subject,
                digest: sha,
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
                let (target, output) = match transition {
                    ValidationChecked { passed: true, .. } => {
                        (NodeStatus::Succeeded, "validated_work_ref")
                    }
                    ValidationChecked { passed: false, .. } => {
                        (NodeStatus::Waiting, "failed_validation_ref")
                    }
                    _ => (NodeStatus::Waiting, "unknown_validation_ref"),
                };
                self.advance(node, NodeStatus::Running, target)?;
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

#[cfg(test)]
mod tests;
