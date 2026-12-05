//! Bind each applied plan repair to the candidate produced by that transaction.
use crate::artifacts::planning_store::PlanningStore;
use crate::core::lifecycle::{
    PlanFindingActionV1, PlanRemediationV1, PlanRepairResult, plan_snapshot,
};
use crate::domain::ArtifactIdentity;

pub(super) fn changes(
    store: &PlanningStore,
    artifacts: &[(String, String)],
    updates: &[(String, String)],
) -> anyhow::Result<Vec<(String, String)>> {
    let mut results = Vec::new();
    for (path, content) in artifacts {
        if !path.starts_with("state/lifecycle_plan_remediations/") {
            continue;
        }
        let repair: PlanRemediationV1 = serde_json::from_str(content)?;
        if !repair
            .dispositions
            .iter()
            .any(|finding| matches!(finding.action, PlanFindingActionV1::RepairPlan { .. }))
        {
            continue;
        }
        for (document, markdown) in updates {
            let Some(feature) = document.strip_prefix("feature:") else {
                continue;
            };
            let Some(identity) = ArtifactIdentity::from_markdown(markdown)? else {
                continue;
            };
            if identity.uid != repair.feature_uid {
                continue;
            }
            let contract = crate::core::workflow::feature_contract(markdown);
            // A repair can yield an intermediate draft. Only reviewable candidates have a return edge.
            if crate::core::lifecycle::PlanSnapshotV1::from_feature(
                feature, &identity, markdown, &contract,
            )
            .is_err()
            {
                continue;
            }
            let candidate = plan_snapshot::from_feature_with_author(
                store, feature, &identity, markdown, &contract,
            )
            .map_err(anyhow::Error::msg)?;
            if candidate.uid == repair.snapshot_uid {
                continue;
            }
            let existing_review_receipts =
                match plan_snapshot::load_persisted(store, &candidate.uid)? {
                    Some(existing) => plan_snapshot::review_observations(store, &existing)?
                        .into_iter()
                        .map(|review| review.receipt)
                        .collect(),
                    None => Vec::new(),
                };
            let binding = PlanRepairResult {
                schema_version: 1,
                feature_uid: repair.feature_uid.parse()?,
                review_receipt_uid: repair.review_receipt_uid.parse()?,
                previous_snapshot_uid: repair.snapshot_uid.parse()?,
                previous_snapshot_sha256: repair.snapshot_hash.clone(),
                result_snapshot_uid: candidate.uid.parse()?,
                result_snapshot_sha256: candidate.content_hash,
                existing_review_receipts,
            };
            let result_path = PlanRepairResult::path(binding.review_receipt_uid);
            let bytes = serde_json::to_string_pretty(&binding)?;
            match store.read(&result_path) {
                Ok(existing) => {
                    let original: PlanRepairResult = serde_json::from_slice(&existing)?;
                    anyhow::ensure!(
                        original
                            == PlanRepairResult {
                                existing_review_receipts: original.existing_review_receipts.clone(),
                                ..binding
                            },
                        "plan repair already identifies a different resulting candidate"
                    );
                }
                Err(crate::artifacts::planning_store::StoreError::Io { source, .. })
                    if source.kind() == std::io::ErrorKind::NotFound =>
                {
                    results.push((result_path, bytes));
                }
                Err(error) => return Err(error.into()),
            }
        }
    }
    Ok(results)
}
