use crate::domain::ArtifactIdentity;

use super::super::store;
use crate::core::lifecycle::plan_snapshot::PlanSnapshotV1;

pub(super) fn reviewed_original_goal(
    planning_store: &crate::artifacts::planning_store::PlanningStore,
    workflow: &crate::core::workflow::Workflow,
    feature_id: &str,
    identity: &ArtifactIdentity,
    markdown: &str,
    approval_contract: &str,
) -> Result<Option<(String, String)>, String> {
    Ok(reviewed_snapshot(
        planning_store,
        workflow,
        feature_id,
        identity,
        markdown,
        approval_contract,
    )?
    .map(|snapshot| (snapshot.original_goal_ref, snapshot.original_goal)))
}

pub(crate) fn reviewed_snapshot(
    planning_store: &crate::artifacts::planning_store::PlanningStore,
    workflow: &crate::core::workflow::Workflow,
    feature_id: &str,
    identity: &ArtifactIdentity,
    markdown: &str,
    approval_contract: &str,
) -> Result<Option<PlanSnapshotV1>, String> {
    let feature_ids_match = crate::core::workflow::feature_ids_in(markdown)
        .iter()
        .any(|id| id == feature_id);
    let contract_matches = crate::core::workflow::feature_contract(markdown) == approval_contract
        && workflow
            .approved_features
            .get(feature_id)
            .map(String::as_str)
            == Some(approval_contract);
    if !feature_ids_match || !contract_matches {
        return Ok(None);
    }
    let lifecycle = crate::core::lifecycle::LifecycleStore::new(planning_store);
    let feature = match lifecycle.load_feature(&identity.uid) {
        Ok(feature) => feature,
        Err(crate::artifacts::planning_store::StoreError::Io { source, .. })
            if source.kind() == std::io::ErrorKind::NotFound =>
        {
            return Ok(None);
        }
        Err(error) => return Err(error.to_string()),
    };
    let workflow_matches = match feature.phase {
        crate::core::lifecycle::FeaturePhase::ReadyToDecompose => workflow.ready(Some(markdown)),
        crate::core::lifecycle::FeaturePhase::Executing => {
            workflow.reviewed_specification.as_deref() == Some(markdown)
                && workflow
                    .brief
                    .as_ref()
                    .is_some_and(|brief| brief.feature_name == feature_id && !brief.ready_for_tasks)
        }
        _ => false,
    };
    if !workflow_matches
        || feature.plan_snapshot_uid.is_none()
        || feature.plan_snapshot_sha256 != feature.approved_plan_sha256
    {
        return Ok(None);
    }
    let Some(uid) = feature.plan_snapshot_uid.as_deref() else {
        return Ok(None);
    };
    let Some(snapshot) = store::load_persisted(planning_store, uid).map_err(|e| e.to_string())?
    else {
        return Ok(None);
    };
    if snapshot.uid != uid
        || snapshot.feature_uid != identity.uid
        || snapshot.feature_id != feature_id
        || snapshot.approval_contract_sha256 != sha256(approval_contract)
        || snapshot.content_hash != feature.plan_snapshot_sha256.as_deref().unwrap_or_default()
        || !store::is_persisted(planning_store, &snapshot).map_err(|e| e.to_string())?
        || !super::super::confirmation::is_current(planning_store, &snapshot)
            .map_err(|e| e.to_string())?
        || !store::has_approved_review(planning_store, &snapshot).map_err(|e| e.to_string())?
    {
        return Ok(None);
    }
    Ok(Some(snapshot))
}

fn sha256(value: &str) -> String {
    use sha2::Digest;
    format!("{:x}", sha2::Sha256::digest(value.as_bytes()))
}
