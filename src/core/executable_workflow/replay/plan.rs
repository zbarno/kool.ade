use super::*;

impl ExecutionView {
    pub(crate) fn rereview_receipt(
        &self,
        receipt: Uuid,
        later: &[crate::core::lifecycle::plan_snapshot::PlanReviewObservation],
    ) -> Option<Uuid> {
        let result = self.plan_repair_results.get(&receipt)?;
        later
            .iter()
            .find(|attempt| result.matches_review(attempt))
            .map(|attempt| attempt.receipt)
    }

    pub(super) fn observe_plan_review(
        &mut self,
        graph: &PlannedGraph,
        node: &str,
        subject: &str,
        attempt: &crate::core::lifecycle::plan_snapshot::PlanReviewObservation,
    ) -> Result<(), String> {
        if graph.template() != "feature-planning-v1"
            || !graph
                .nodes()
                .iter()
                .any(|n| n.node_id == node && n.node_type == NodeType::ReviewLoop)
            || self.nodes.get(node) != Some(&NodeStatus::Waiting)
            || self.waiting_for.get(node).map(String::as_str) != Some(subject)
            || attempt.receipt.is_nil()
            || attempt.snapshot.is_nil()
            || !digest(&attempt.snapshot_sha256)
            || attempt.recorded_at_ms == 0
            || attempt.reviewer_run.trim().is_empty()
        {
            return Err("review observation differs from its durable wait".into());
        }
        let seen = self
            .plan_review_attempts
            .entry(node.to_owned())
            .or_default();
        if seen.iter().any(|other| other.receipt == attempt.receipt) {
            return Err("duplicate review observation".into());
        }
        seen.push(attempt.clone());
        Ok(())
    }

    pub(super) fn observe_remediation(
        &mut self,
        node: &str,
        subject: &str,
        receipt: Uuid,
        hash: &str,
        result: Option<&crate::core::lifecycle::PlanRepairResult>,
    ) -> Result<(), String> {
        use crate::harness::prompt_catalog::ReviewOutcomeV1;
        if self.waiting_for.get(node).map(String::as_str) != Some(subject)
            || !digest(hash)
            || self.plan_remediations.contains_key(&receipt)
            || !self.plan_review_attempts.get(node).is_some_and(|attempts| {
                attempts.iter().any(|a| {
                    a.receipt == receipt
                        && a.outcome == Some(ReviewOutcomeV1::BlockingFindings)
                        && result.is_none_or(|repair| repair.matches_source(a))
                })
            })
        {
            return Err("remediation does not match a pending review finding".into());
        }
        if let Some(result) = result {
            self.plan_repair_results.insert(receipt, result.clone());
        }
        self.plan_remediations.insert(receipt, hash.into());
        Ok(())
    }

    pub(super) fn request_plan_review(
        &mut self,
        graph: &PlannedGraph,
        node: &str,
        subject: &str,
    ) -> Result<(), String> {
        let producer = graph
            .nodes()
            .iter()
            .find(|n| n.node_id == node && n.node_type == NodeType::ReviewLoop)
            .and_then(|review| review.arguments["subject"]["node"].as_str());
        let expected = producer.and_then(|id| self.artifacts.get(id)?.get("artifact_ref"));
        if graph.template() != "feature-planning-v1"
            || expected.map(String::as_str) != Some(subject)
        {
            return Err("plan review subject differs from its recorded input".into());
        }
        self.advance(node, NodeStatus::Running, NodeStatus::Waiting)?;
        self.waiting_for.insert(node.to_owned(), subject.to_owned());

        Ok(())
    }
    pub(super) fn record_plan_review(
        &mut self,
        graph: &PlannedGraph,
        node: &str,
        subject: &str,
        evidence: &ReviewedPlan,
    ) -> Result<(), String> {
        if !graph
            .nodes()
            .iter()
            .any(|n| n.node_id == node && n.node_type == NodeType::ReviewLoop)
            || self.waiting_for.get(node).map(String::as_str) != Some(subject)
            || !digest(&evidence.sha256)
            || evidence.snapshot.is_nil()
            || evidence.user_confirmation.is_nil()
            || evidence.independent_review.is_nil()
            || evidence.user_confirmation == evidence.independent_review
        {
            return Err("plan review evidence disagrees with its durable wait".into());
        }
        if let Some(attempts) = self.plan_review_attempts.get(node)
            && !attempts
                .iter()
                .any(|attempt| evidence.matches_observation(attempt))
        {
            return Err("review completion disagrees with the observed review receipts".into());
        }
        self.reviewed_plans
            .insert(node.to_owned(), evidence.clone());
        self.advance(node, NodeStatus::Waiting, NodeStatus::Succeeded)?;
        self.waiting_for.remove(node);
        self.artifacts
            .entry(node.to_owned())
            .or_default()
            .insert("approved_artifact_ref".into(), evidence.sha256.clone());

        Ok(())
    }
    pub(super) fn record_plan_approval(
        &mut self,
        graph: &PlannedGraph,
        node: &str,
        subject: &str,
        receipt: &crate::core::lifecycle::GateReceipt,
    ) -> Result<(), String> {
        use crate::core::lifecycle::{GateActor, GateDecision};
        receipt.validate()?;
        let approval = graph
            .nodes()
            .iter()
            .find(|n| n.node_id == node && n.node_type == NodeType::Approval);
        let reviewed = approval
            .and_then(|n| n.arguments["subject"]["node"].as_str())
            .and_then(|reviewer| self.reviewed_plans.get(reviewer))
            .ok_or("approval has no independently reviewed snapshot")?;
        if receipt.subject_uid != reviewed.snapshot.to_string()
            || reviewed.sha256 != subject
            || !receipt
                .evidence_refs
                .contains(&format!("user_confirmation:{}", reviewed.user_confirmation))
            || !receipt.evidence_refs.contains(&format!(
                "independent_review:{}",
                reviewed.independent_review
            ))
        {
            return Err("approval refers to different native review evidence".into());
        }
        if graph.template() != "feature-planning-v1"
            || !approval.is_some_and(|n| n.arguments["kind"] == "implementation_plan")
            || self.waiting_for.get(node).map(String::as_str) != Some(subject)
            || receipt.subject_sha256 != subject
            || receipt.actor != GateActor::User
            || receipt.decision != GateDecision::Approved
            || !receipt
                .evidence_refs
                .iter()
                .any(|r| r == "policy:feature-plan-approval/v1")
        {
            return Err("implementation approval differs from its actor, policy or subject".into());
        }
        self.advance(node, NodeStatus::Waiting, NodeStatus::Succeeded)?;
        self.waiting_for.remove(node);
        let outputs = self.artifacts.entry(node.to_owned()).or_default();
        outputs.insert("approved_artifact_ref".into(), subject.to_owned());
        outputs.insert("receipt_ref".into(), receipt.receipt_uid.clone());

        Ok(())
    }
}
