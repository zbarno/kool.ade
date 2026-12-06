//! Type-check prerequisites for the code-changing Feature template. Real
//! dispatch must still verify the live plan, claim, evidence and Git intent.
use super::*;

impl Node {
    pub(super) fn implementation_outputs(&self, inputs: &Inputs<'_>) -> Result<Outputs, String> {
        use Product::*;
        let a = &self.arguments;
        match self.node_type {
            NodeType::Activity if self.arguments_exactly(&["capability", "inputs"]) => {
                let values = &a["inputs"];
                match a["capability"].as_str() {
                    Some("workspace.prepare") => {
                        inputs.fields(values, &[("plan", ApprovedPlan)])?;
                        Ok([("workspace_ref", Workspace)].into())
                    }
                    Some("implementation.decompose") => {
                        inputs.fields(values, &[("plan", ApprovedPlan)])?;
                        if !inputs
                            .upstream
                            .iter()
                            .any(|id| inputs.outputs[id].values().any(|p| *p == Workspace))
                        {
                            return Err("task decomposition requires a prepared workspace".into());
                        }
                        Ok([("task_graph_ref", TaskGraph)].into())
                    }
                    Some("qa.execute_required") => {
                        inputs.fields(values, &[("review", ReviewEvidence)])?;
                        Ok([("evidence_ref", QaEvidence)].into())
                    }
                    Some("specification.reconcile") => {
                        inputs.fields(
                            values,
                            &[("plan", ApprovedPlan), ("qa_evidence", QaEvidence)],
                        )?;
                        Ok([("result_ref", Reconciliation)].into())
                    }
                    Some("github.publish_pr_if_authorized") => {
                        inputs.fields(
                            values,
                            &[
                                ("review", ReviewEvidence),
                                ("qa", QaEvidence),
                                ("reconciliation", Reconciliation),
                            ],
                        )?;
                        // Different branches may each produce valid evidence.
                        // Publication consumes a single consistent evidence chain.
                        let producer = |field: &str| -> &Node {
                            inputs.nodes[values[field]["node"]
                                .as_str()
                                .expect("validated output reference")]
                        };
                        if producer("qa").arguments["inputs"]["review"] != values["review"]
                            || producer("reconciliation").arguments["inputs"]["qa_evidence"]
                                != values["qa"]
                        {
                            return Err("publication evidence refers to different work".into());
                        }
                        Ok([("pull_request_ref", PullRequest)].into())
                    }
                    Some("github.observe_checks") => {
                        inputs.fields(values, &[("pr", PullRequest)])?;
                        if inputs
                            .nodes
                            .values()
                            .filter(|n| {
                                n.arguments.get("capability").and_then(|v| v.as_str())
                                    == Some("github.observe_checks")
                            })
                            .count()
                            != 1
                        {
                            return Err(
                                "implementation supports one hosted check observation".into()
                            );
                        }
                        Ok([("hosted_checks_ref", HostedChecks)].into())
                    }
                    _ => Err("unknown Feature implementation capability".into()),
                }
            }
            NodeType::TaskGroup
                if self.arguments_exactly(&["task_source", "agent_role", "max_parallel"])
                    && a["agent_role"] == "implementation"
                    && a["max_parallel"]
                        .as_u64()
                        .is_some_and(|n| (1..=3).contains(&n)) =>
            {
                inputs.require(&a["task_source"], TaskGraph)?;
                Ok([("merged_work_ref", ImplementedWork)].into())
            }
            NodeType::RepairLoop
                if self.arguments_exactly(&[
                    "subject",
                    "validation_recipe",
                    "repair_role",
                    "max_attempts",
                ]) && a["validation_recipe"] == "project_quality_gates"
                    && a["repair_role"] == "implementation"
                    && a["max_attempts"]
                        .as_u64()
                        .is_some_and(|n| (1..=3).contains(&n)) =>
            {
                inputs.require(&a["subject"], ImplementedWork)?;
                Ok([("validated_work_ref", ValidatedWork)].into())
            }
            NodeType::ReviewLoop
                if self.arguments_exactly(&[
                    "subject",
                    "reviewer_role",
                    "remediation_role",
                    "max_attempts",
                ]) && a["reviewer_role"] == "code_reviewer"
                    && a["remediation_role"] == "implementation"
                    && a["max_attempts"]
                        .as_u64()
                        .is_some_and(|n| (1..=3).contains(&n)) =>
            {
                inputs.require(&a["subject"], ValidatedWork)?;
                Ok([("evidence_ref", ReviewEvidence)].into())
            }
            NodeType::Complete if self.arguments_exactly(&["outputs"]) => {
                if a["outputs"].get("hosted_checks_ref").is_some() {
                    inputs.fields(
                        &a["outputs"],
                        &[("pr_ref", PullRequest), ("hosted_checks_ref", HostedChecks)],
                    )?;
                    let observer = a["outputs"]["hosted_checks_ref"]["node"]
                        .as_str()
                        .expect("validated check output reference");
                    if inputs.nodes[observer].arguments["inputs"]["pr"] != a["outputs"]["pr_ref"] {
                        return Err("hosted checks refer to a different pull request".into());
                    }
                } else {
                    inputs.fields(&a["outputs"], &[("pr_ref", PullRequest)])?;
                }
                Ok(Outputs::new())
            }
            _ => Err("node exceeds the Feature implementation contract".into()),
        }
    }
}
