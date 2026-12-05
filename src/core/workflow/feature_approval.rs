use super::*;
mod confirmation;
mod contract;
pub use contract::feature_contract;

pub fn approve_feature<R: crate::artifacts::planning_store::PlanningRoot + ?Sized>(
    repo: &R,
    workflow: &mut Workflow,
    id: &str,
) -> anyhow::Result<String> {
    approve_feature_if_current(repo, workflow, id, None)
}

pub fn approve_feature_if_current<R: crate::artifacts::planning_store::PlanningRoot + ?Sized>(
    repo: &R,
    workflow: &mut Workflow,
    id: &str,
    expected_contract: Option<&str>,
) -> anyhow::Result<String> {
    let store = repo.planning_store();
    let expected_revision = store.revision()?;
    let receipt = approve_feature_if_current_with_revision(
        repo,
        workflow,
        id,
        expected_contract,
        &expected_revision,
    )?;
    receipt
        .save_result
        .map_err(|error| anyhow::anyhow!("approval saved but checkpoint failed: {error}"))
}

#[derive(Debug)]
pub struct FeatureApprovalReceipt {
    pub planning_revision: String,
    pub save_result: Result<String, String>,
}

pub fn approve_feature_if_current_with_revision<
    R: crate::artifacts::planning_store::PlanningRoot + ?Sized,
>(
    repo: &R,
    workflow: &mut Workflow,
    id: &str,
    expected_contract: Option<&str>,
    expected_revision: &str,
) -> anyhow::Result<FeatureApprovalReceipt> {
    approve_feature_if_current_with_snapshot_with_revision(
        repo,
        workflow,
        id,
        expected_contract,
        None,
        expected_revision,
    )
}

pub fn approve_feature_if_current_with_snapshot_with_revision<
    R: crate::artifacts::planning_store::PlanningRoot + ?Sized,
>(
    repo: &R,
    workflow: &mut Workflow,
    id: &str,
    expected_contract: Option<&str>,
    expected_snapshot_hash: Option<&str>,
    expected_revision: &str,
) -> anyhow::Result<FeatureApprovalReceipt> {
    // Writer section: this feature-scoped record write shares the transaction
    // lock with background turns/reconciliation.
    let guard = crate::core::writer_gate::acquire();
    let store = repo.planning_store();
    let text = crate::artifacts::product_docs::current_document(repo, &format!("feature:{id}"))?
        .ok_or_else(|| anyhow::anyhow!("Feature {id} is not published or proposed"))?;
    crate::core::specification::validate_feature(id, &text)?;
    let metadata = crate::domain::ChangeMetadata::require_markdown(&text)?;
    let status = metadata.status;
    anyhow::ensure!(
        status.approval_eligible(),
        "Only a ready or already implementing feature may be approved"
    );
    let current_workflow = crate::artifacts::task_docs::load_workflow(repo)?;
    let comparison_ready = current_workflow
        .plan_comparisons
        .get(id)
        .is_some_and(|record| {
            record.status == PlanComparisonStatus::Adopted && record.selected_plan.is_some()
        });
    anyhow::ensure!(
        metadata.schema_version != 2 || comparison_ready,
        "Compare and adopt a plan before approving this feature"
    );
    let contract = feature_contract(&text);
    anyhow::ensure!(!contract.trim().is_empty(), "Feature contract is empty");
    anyhow::ensure!(
        expected_contract.is_none_or(|expected| expected == contract),
        "The feature changed since it was displayed. Refresh and review its current specification."
    );
    let identity = crate::domain::ArtifactIdentity::from_markdown(&text)?
        .ok_or_else(|| anyhow::anyhow!("Feature has no stable artifact identity"))?;
    let plan_snapshot = crate::core::lifecycle::plan_snapshot::from_feature_with_author(
        &store, id, &identity, &text, &contract,
    )
    .map_err(anyhow::Error::msg)?;
    let lifecycle = crate::core::lifecycle::LifecycleStore::new(&store);
    match lifecycle.load_feature(&identity.uid) {
        Ok(_) => {
            lifecycle.ensure_product_specification_current(&identity.uid)?;
            lifecycle.ensure_no_pending_spec_triggers(&identity.uid)?;
        }
        Err(crate::artifacts::planning_store::StoreError::Io { source, .. })
            if source.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    anyhow::ensure!(
        expected_snapshot_hash.is_none_or(|expected| expected == plan_snapshot.content_hash),
        "The feature changed since its plan snapshot was displayed. Refresh and review the current plan."
    );
    let snapshot_change =
        crate::core::lifecycle::plan_snapshot::record_change(&store, &plan_snapshot)?;
    let confirmation_change = confirmation::record_user_approval(&store, &plan_snapshot)?;
    // Another conversation may have saved a brief or another approval since display.
    *workflow = crate::artifacts::task_docs::load_workflow(repo)?;
    workflow
        .approved_features
        .insert(id.to_string(), contract.clone());
    let (mut changes, mut checks) =
        crate::artifacts::task_docs::workflow_record_changes(repo, workflow)?;
    if let Some((path, bytes, check)) = snapshot_change {
        changes.push((path, bytes));
        checks.push(check);
    }
    if let Some((path, bytes, check)) = confirmation_change {
        changes.push((path, bytes));
        checks.push(check);
    }
    let (_, planning_revision) = store.transaction_with_revision_and_record_revisions(
        &changes,
        Some(expected_revision),
        &checks,
    )?;
    *workflow = crate::artifacts::task_docs::load_workflow(repo)?;
    let result = Ok(planning_revision.clone());
    crate::persistence::feature_approvals::record(&store.local_root(), id, &contract)?;
    drop(guard);
    Ok(FeatureApprovalReceipt {
        planning_revision,
        save_result: result,
    })
}

pub fn feature_approved<R: crate::artifacts::planning_store::PlanningRoot + ?Sized>(
    repo: &R,
    workflow: &Workflow,
    id: &str,
) -> bool {
    let Some(snapshot) = native_approved_snapshot(repo, workflow, id) else {
        return false;
    };
    crate::core::executable_workflow::feature::operator_approved(&repo.planning_store(), &snapshot)
        .unwrap_or(false)
}

pub(crate) fn task_generation_approved(
    store: &crate::artifacts::planning_store::PlanningStore,
    workflow: &Workflow,
    id: &str,
) -> bool {
    let Some(snapshot) = native_approved_snapshot(store, workflow, id) else {
        return false;
    };
    crate::core::executable_workflow::feature::operator_approved(store, &snapshot).unwrap_or(false)
        && crate::core::executable_workflow::feature::decomposition::authorized(store, &snapshot)
}

pub(crate) fn native_approved_snapshot<
    R: crate::artifacts::planning_store::PlanningRoot + ?Sized,
>(
    repo: &R,
    workflow: &Workflow,
    id: &str,
) -> Option<crate::core::lifecycle::PlanSnapshotV1> {
    let Ok(Some(text)) =
        crate::artifacts::product_docs::current_document(repo, &format!("feature:{id}"))
    else {
        return None;
    };
    let Ok(metadata) = crate::domain::ChangeMetadata::require_markdown(&text) else {
        return None;
    };
    let comparison_ready = workflow.plan_comparisons.get(id).is_some_and(|record| {
        record.status == PlanComparisonStatus::Adopted && record.selected_plan.is_some()
    });
    if metadata.schema_version == 2 && !comparison_ready {
        return None;
    }
    let contract = feature_contract(&text);
    if !crate::persistence::feature_approvals::contains(
        &repo.planning_store().local_root(),
        id,
        &contract,
    ) {
        return None;
    }
    let Ok(Some(identity)) = crate::domain::ArtifactIdentity::from_markdown(&text) else {
        return None;
    };
    let store = repo.planning_store();
    let Ok(snapshot) = crate::core::lifecycle::plan_snapshot::from_feature_with_author(
        &store, id, &identity, &text, &contract,
    ) else {
        return None;
    };
    (crate::core::lifecycle::plan_snapshot::is_persisted(&store, &snapshot).unwrap_or(false)
        && crate::core::lifecycle::plan_snapshot::has_current_user_confirmation(&store, &snapshot)
            .unwrap_or(false)
        && crate::core::lifecycle::plan_snapshot::has_approved_review(&store, &snapshot)
            .unwrap_or(false))
    .then_some(snapshot)
}

#[path = "feature_approval/review.rs"]
mod review;
pub use review::{record_plan_arbitration_if_current, record_plan_review_if_current};

pub fn feature_approval_lapsed<R: crate::artifacts::planning_store::PlanningRoot + ?Sized>(
    repo: &R,
    workflow: &Workflow,
    id: &str,
) -> bool {
    let Some(previous_contract) = workflow.approved_features.get(id) else {
        return false;
    };
    let local_root = repo.planning_store().local_root();
    if !crate::persistence::feature_approvals::contains(&local_root, id, previous_contract) {
        return false;
    }
    let Ok(Some(text)) =
        crate::artifacts::product_docs::current_document(repo, &format!("feature:{id}"))
    else {
        return false;
    };
    feature_contract(&text) != *previous_contract
}
