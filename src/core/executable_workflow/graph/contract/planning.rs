use super::*;

impl Node {
    pub(super) fn planning_outputs(&self, inputs: &Inputs<'_>) -> Result<Outputs, String> {
        use Product::*;
        let a = &self.arguments;
        match self.node_type {
            NodeType::Activity
                if self.arguments_exactly(&["capability", "inputs"])
                    && a["capability"] == "repository.inspect" =>
            {
                inputs.fields(&a["inputs"], &[("intent", Intent)])?;
                Ok([("artifact_ref", Context)].into())
            }
            NodeType::Agent
                if self.arguments_exactly(&["role", "operation", "inputs"])
                    && a["role"] == "manager" =>
            {
                match a["operation"].as_str() {
                    Some("specification.generate") => {
                        inputs
                            .fields(&a["inputs"], &[("request", Request), ("context", Context)])?;
                        Ok([("artifact_ref", Specification)].into())
                    }
                    Some("planning.generate") => {
                        inputs.fields(&a["inputs"], &[("specification", Specification)])?;
                        Ok([("artifact_ref", Plan)].into())
                    }
                    _ => Err("unknown planning agent operation".into()),
                }
            }
            NodeType::ReviewLoop
                if self.arguments_exactly(&[
                    "reviewer_role",
                    "remediation_role",
                    "subject",
                    "max_attempts",
                ]) && a["reviewer_role"] == "independent_plan_reviewer"
                    && a["remediation_role"] == "manager"
                    && a["max_attempts"]
                        .as_u64()
                        .is_some_and(|count| (1..=3).contains(&count)) =>
            {
                inputs.require(&a["subject"], Plan)?;
                Ok([("approved_artifact_ref", ReviewedPlan)].into())
            }
            NodeType::Approval
                if self.arguments_exactly(&["kind", "subject"])
                    && a["kind"] == "implementation_plan" =>
            {
                inputs.require(&a["subject"], ReviewedPlan)?;
                Ok([
                    ("approved_artifact_ref", ApprovedPlan),
                    ("receipt_ref", Receipt),
                ]
                .into())
            }
            NodeType::Complete if self.arguments_exactly(&["outputs"]) => {
                inputs.fields(
                    &a["outputs"],
                    &[
                        ("approved_plan", ApprovedPlan),
                        ("approval_receipt", Receipt),
                    ],
                )?;
                let fields = &a["outputs"];
                if fields["approved_plan"]["node"] != fields["approval_receipt"]["node"] {
                    return Err("approved plan and receipt must come from the same approval".into());
                }
                Ok(Outputs::new())
            }
            _ => Err("node exceeds the Feature planning contract".into()),
        }
    }
}
