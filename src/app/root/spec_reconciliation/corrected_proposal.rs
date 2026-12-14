use crate::{app::session::Project, core::lifecycle::LifecycleStore};
use sha2::Digest as _;

fn record_exists(
    store: &crate::artifacts::planning_store::PlanningStore,
    path: &str,
) -> Result<bool, String> {
    match store.read(path) {
        Ok(_) => Ok(true),
        Err(crate::artifacts::planning_store::StoreError::Io { source, .. })
            if source.kind() == std::io::ErrorKind::NotFound =>
        {
            Ok(false)
        }
        Err(error) => Err(error.to_string()),
    }
}

pub(crate) fn request_corrected_proposal(
    project: &mut Project,
    ticket: &str,
    expected_revision: u64,
    proposal_sha256: &str,
    base_spec_sha256: &str,
) -> Result<(), String> {
    let planning_item_uid = project
        .task_documents
        .iter()
        .find(|document| document.path == ticket)
        .and_then(|document| document.identity.as_ref())
        .map(|identity| identity.uid.as_str())
        .ok_or_else(|| "The task has no persisted planning-item identity.".to_owned())?;
    let lifecycle = LifecycleStore::new(&project.state.planning_store);
    let task = lifecycle
        .task_for_planning_item(planning_item_uid)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "The task has no lifecycle record.".to_owned())?;
    if task.revision != expected_revision
        || task.planning_item_uid.as_deref() != Some(planning_item_uid)
        || task.spec_reconciliation_proposal_sha256.as_deref() != Some(proposal_sha256)
        || task.spec_reconciliation_spec_sha256.as_deref() != Some(base_spec_sha256)
    {
        return Err("The saved proposal changed. Reopen Task Details and review it again.".into());
    }
    let json = task
        .spec_reconciliation_proposal_json
        .as_deref()
        .ok_or_else(|| "The saved proposal is unavailable.".to_owned())?;
    let proposal: crate::harness::prompt_catalog::SpecDeltaV1 =
        serde_json::from_str(json).map_err(|_| "The saved proposal is invalid.".to_owned())?;
    let recomputed_json = serde_json::to_string(&proposal).map_err(|error| error.to_string())?;
    let recomputed_digest = format!("{:x}", sha2::Sha256::digest(recomputed_json.as_bytes()));
    if recomputed_json != json || recomputed_digest != proposal_sha256 {
        return Err("The saved proposal failed its integrity check.".into());
    }

    let current_spec_sha256 =
        crate::core::lifecycle::product_spec::current_product_hash(&project.state.planning_store)
            .map_err(|error| error.to_string())?;
    if current_spec_sha256 != base_spec_sha256 {
        return Err(
            "The current specification changed. Reconciliation must be refreshed first.".into(),
        );
    }
    let (approval_path, publication_path, pending_path) = (
        format!(
            "state/lifecycle_spec_approvals/{}-{proposal_sha256}.json",
            task.task_uid
        ),
        format!(
            "state/spec_publications/{}-{proposal_sha256}.json",
            task.task_uid
        ),
        format!(
            "state/spec_publications/pending/{}-{proposal_sha256}.json",
            task.task_uid
        ),
    );
    if record_exists(&project.state.planning_store, &approval_path)?
        || record_exists(&project.state.planning_store, &publication_path)?
        || record_exists(&project.state.planning_store, &pending_path)?
    {
        return Err("This proposal already has approval or publication activity.".into());
    }
    let (_, _, prepared_spec_sha256) =
        crate::app::root::spec_reconciliation::prepare(project, &task)?;
    if prepared_spec_sha256 != base_spec_sha256 {
        return Err("The reviewed specification changed during proposal preparation.".into());
    }

    let event_uid = uuid::Uuid::new_v5(
        &uuid::Uuid::NAMESPACE_OID,
        format!(
            "spec-correction-request:v1:{}:{expected_revision}:{base_spec_sha256}:{proposal_sha256}",
            task.task_uid
        )
        .as_bytes(),
    )
    .to_string();
    lifecycle
        .request_spec_reconciliation_correction(
            &task.task_uid,
            expected_revision,
            &event_uid,
            current_spec_sha256,
            proposal_sha256.to_owned(),
        )
        .map_err(|error| error.to_string())?;
    project.activity.pending.push(format!(
        "A corrected specification proposal was requested for task {}. It will return for review and will not be approved automatically.",
        task.task_uid
    ));
    Ok(())
}
