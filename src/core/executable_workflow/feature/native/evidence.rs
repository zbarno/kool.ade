//! Resolve the current native plan and its durable, actor-bound lifecycle receipts.
use super::*;
mod attempts;
use crate::core::executable_workflow::ReviewedPlan;
use crate::core::lifecycle::{
    FeaturePhase, GateActor, GateDecision, LifecycleStore, plan_snapshot,
};

pub(in crate::core::executable_workflow::feature) enum Evidence {
    Unbound,
    Waiting,
    Remediated {
        receipt: Uuid,
        digest: String,
        result: Option<Box<crate::core::lifecycle::PlanRepairResult>>,
    },
    Approved(ReviewedPlan),
    Observed(plan_snapshot::PlanReviewObservation),
}

pub(in crate::core::executable_workflow::feature) fn current(
    store: &PlanningStore,
    key: DefinitionKey,
    execution: Uuid,
    review: &str,
    subject: &str,
) -> anyhow::Result<Evidence> {
    let Some(binding) = binding(store, key, execution, review, subject)? else {
        return Ok(Evidence::Unbound);
    };
    current_bound(store, key, execution, review, subject, &binding)
}

pub(in crate::core::executable_workflow::feature) fn at_wait(
    store: &PlanningStore,
    key: DefinitionKey,
    execution: Uuid,
    review: &str,
    subject: &str,
    view: &ExecutionView,
) -> anyhow::Result<Evidence> {
    let Some(binding) = binding(store, key, execution, review, subject)? else {
        return Ok(Evidence::Unbound);
    };
    let observed = view
        .plan_review_attempts
        .get(review)
        .map(Vec::as_slice)
        .unwrap_or_default();
    for attempt in observed {
        if !view.plan_remediations.contains_key(&attempt.receipt)
            && let Some(digest) = attempts::remediation(store, &binding.feature_uid, attempt)?
        {
            return Ok(Evidence::Remediated {
                receipt: attempt.receipt,
                digest,
                result: attempts::repair_result(store, &binding.feature_uid, attempt)?
                    .map(Box::new),
            });
        }
    }
    let evidence = current_bound(store, key, execution, review, subject, &binding)?;
    if let Some(attempt) = attempts::next(store, &binding, observed)? {
        return Ok(Evidence::Observed(attempt));
    }
    if let Evidence::Approved(approval) = &evidence {
        anyhow::ensure!(
            observed
                .iter()
                .any(|entry| approval.matches_observation(entry)),
            "independent review receipt missing from workflow history"
        );
    }
    Ok(evidence)
}

fn current_bound(
    store: &PlanningStore,
    key: DefinitionKey,
    execution: Uuid,
    review: &str,
    subject: &str,
    binding: &Binding,
) -> anyhow::Result<Evidence> {
    let goal = match LifecycleStore::new(store).load_feature(&binding.feature_uid) {
        Ok(goal) => goal,
        Err(StoreError::Io { source, .. }) if source.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Evidence::Waiting);
        }
        Err(error) => return Err(error.into()),
    };
    if !matches!(
        goal.phase,
        FeaturePhase::ReadyToDecompose
            | FeaturePhase::Decomposing
            | FeaturePhase::Executing
            | FeaturePhase::Complete
    ) {
        return Ok(Evidence::Waiting);
    }
    let definition = StoredDefinition::load(store, key)?;
    let producer = definition
        .graph
        .nodes()
        .iter()
        .find(|n| n.node_id == review && n.node_type == NodeType::ReviewLoop)
        .and_then(|n| n.arguments["subject"]["node"].as_str())
        .ok_or_else(|| anyhow::anyhow!("reviewed proposal is absent from the graph"))?;
    read_presentation(store, key, execution, producer, subject)?;
    let workflow = crate::artifacts::task_docs::load_workflow(store)?;
    if !workflow
        .plan_comparisons
        .get(&binding.feature_id)
        .is_some_and(|record| {
            record.status == crate::core::workflow::PlanComparisonStatus::Adopted
                && record.selected_plan.is_some()
        })
    {
        return Ok(Evidence::Waiting);
    }
    let Some(snapshot) =
        crate::core::workflow::native_approved_snapshot(store, &workflow, &binding.feature_id)
    else {
        return Ok(Evidence::Waiting);
    };
    anyhow::ensure!(
        snapshot.feature_uid == binding.feature_uid,
        "approved Feature identity changed"
    );
    anyhow::ensure!(
        snapshot.original_goal_ref == format!("task_intent:{}#original_goal", key.task_intent),
        "approved snapshot belongs to another task intent"
    );
    if goal.plan_snapshot_uid.as_ref() != Some(&snapshot.uid)
        || goal.approved_plan_sha256.as_ref() != Some(&snapshot.content_hash)
        || goal.plan_snapshot_sha256.as_ref() != Some(&snapshot.content_hash)
    {
        return Ok(Evidence::Waiting);
    }
    plan_snapshot::current_readiness(store, &snapshot).map_err(anyhow::Error::msg)?;
    let user = plan_snapshot::user_confirmation_receipt(store, &snapshot)?
        .ok_or_else(|| anyhow::anyhow!("missing user confirmation"))?;
    let reviewer = plan_snapshot::plan_review_receipt(store, &snapshot)?
        .ok_or_else(|| anyhow::anyhow!("missing plan review"))?;
    for (receipt, actor) in [
        (&user, GateActor::User),
        (&reviewer, GateActor::IndependentReviewer),
    ] {
        receipt.validate().map_err(anyhow::Error::msg)?;
        anyhow::ensure!(
            receipt.actor == actor
                && receipt.decision == GateDecision::Approved
                && receipt.subject_uid == snapshot.uid
                && receipt.subject_sha256 == snapshot.content_hash,
            "receipt is not approval of the current plan snapshot"
        );
    }
    anyhow::ensure!(
        reviewer.author_run_id == snapshot.author_run_id
            && reviewer.author_session_id == snapshot.author_session_id,
        "review receipt does not identify the plan author"
    );
    Ok(Evidence::Approved(ReviewedPlan {
        snapshot: Uuid::parse_str(&snapshot.uid)?,
        sha256: snapshot.content_hash,
        user_confirmation: Uuid::parse_str(&user.receipt_uid)?,
        independent_review: Uuid::parse_str(&reviewer.receipt_uid)?,
    }))
}

fn binding(
    store: &PlanningStore,
    key: DefinitionKey,
    execution: Uuid,
    review: &str,
    subject: &str,
) -> anyhow::Result<Option<Binding>> {
    let path = format!("{}/native/{}/{review}.json", key.directory(), execution);
    let binding: Binding = match store.read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)?,
        Err(StoreError::Io { source, .. }) if source.kind() == std::io::ErrorKind::NotFound => {
            return Ok(None);
        }
        Err(error) => return Err(error.into()),
    };
    anyhow::ensure!(
        binding.schema_version == 1
            && binding.key == key
            && binding.execution == execution
            && binding.project == store.project_id
            && binding.review_node == review
            && binding.subject == subject,
        "native workflow binding disagrees with the reviewed graph input"
    );
    Ok(Some(binding))
}
