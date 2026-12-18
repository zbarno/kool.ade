use super::PlanReviewOutcome;

pub(crate) fn validate_persisted_review(
    project: &crate::app::session::Project,
    outcome: &PlanReviewOutcome,
    expected_revision: &str,
) -> Result<String, String> {
    let captured_revision = outcome
        .recovery_revision
        .as_deref()
        .ok_or_else(|| "saved plan review has no captured planning revision".to_owned())?;
    if captured_revision != expected_revision {
        return Err("saved plan review planning revision changed before synchronization".into());
    }
    let store = &project.state.planning_store;
    if store.revision().map_err(|error| error.to_string())? != expected_revision {
        return Err("planning evidence changed before saved plan review synchronization".into());
    }
    if project.state.baseline_planning_revision != expected_revision {
        return Err(
            "project planning revision changed before saved plan review synchronization".into(),
        );
    }
    let text = crate::artifacts::product_docs::current_document(
        &project.state.planning_store,
        &format!("feature:{}", outcome.feature_id),
    )
    .map_err(|error| error.to_string())?
    .ok_or_else(|| "confirmed feature is no longer published or proposed".to_owned())?;
    let text = text.as_str();
    let identity = crate::domain::ArtifactIdentity::from_markdown(text)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "feature identity is missing".to_owned())?;
    let contract = crate::core::workflow::feature_contract(text);
    if !crate::persistence::feature_approvals::contains(
        &store.local_root(),
        &outcome.feature_id,
        &contract,
    ) {
        return Err("saved plan review no longer has current user confirmation".into());
    }
    let snapshot = crate::core::lifecycle::plan_snapshot::from_feature_with_author(
        store,
        &outcome.feature_id,
        &identity,
        text,
        &contract,
    )
    .map_err(|error| error.to_string())?;
    if snapshot.uid != outcome.snapshot_uid || snapshot.content_hash != outcome.snapshot_hash {
        return Err("saved plan review no longer matches the current exact snapshot".into());
    }
    if !crate::core::lifecycle::plan_snapshot::is_persisted(store, &snapshot)
        .map_err(|error| error.to_string())?
    {
        return Err("saved plan review snapshot is no longer persisted".into());
    }
    if !crate::core::lifecycle::plan_snapshot::has_current_user_confirmation(store, &snapshot)
        .map_err(|error| error.to_string())?
    {
        return Err("saved plan review has no current matching user confirmation".into());
    }
    let receipt = outcome
        .persisted_receipt
        .as_ref()
        .ok_or_else(|| "saved plan review receipt is missing".to_owned())?;
    let current_receipt =
        crate::core::lifecycle::plan_snapshot::plan_review_receipt(store, &snapshot)
            .map_err(|error| error.to_string())?
            .ok_or_else(|| "saved plan review receipt is missing".to_owned())?;
    let current_verdict =
        crate::core::lifecycle::plan_snapshot::plan_review_verdict(store, &snapshot)
            .map_err(|error| error.to_string())?
            .ok_or_else(|| "saved plan review verdict is missing".to_owned())?;
    if current_receipt != *receipt || current_verdict != outcome.verdict {
        return Err("saved plan review changed before synchronization".into());
    }
    if store.revision().map_err(|error| error.to_string())? != expected_revision {
        return Err("planning evidence changed during saved plan review synchronization".into());
    }
    Ok(expected_revision.to_owned())
}
