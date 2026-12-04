use super::*;
use crate::core::lifecycle::plan_snapshot::PlanReviewObservation;

pub(super) fn next(
    store: &PlanningStore,
    binding: &Binding,
    observed: &[PlanReviewObservation],
) -> anyhow::Result<Option<PlanReviewObservation>> {
    let goal_ref = format!("task_intent:{}#original_goal", binding.key.task_intent);
    let mut pending = Vec::new();
    for path in store.list_record_paths("state/lifecycle_plan_reviews")? {
        let uid = std::path::Path::new(&path)
            .file_stem()
            .and_then(|s| s.to_str())
            .ok_or_else(|| anyhow::anyhow!("invalid native review identity"))?;
        let Some(snapshot) = plan_snapshot::load_persisted(store, uid)? else {
            continue;
        };
        if snapshot.feature_uid == binding.feature_uid && snapshot.original_goal_ref == goal_ref {
            pending.extend(
                plan_snapshot::review_observations(store, &snapshot)?
                    .into_iter()
                    .filter(|attempt| {
                        !observed
                            .iter()
                            .any(|prior| prior.receipt == attempt.receipt)
                    }),
            );
        }
    }
    pending.sort_by_key(|a| a.recorded_at_ms);
    Ok(pending.into_iter().next())
}

pub(super) fn remediation(
    store: &PlanningStore,
    feature: &str,
    attempt: &PlanReviewObservation,
) -> anyhow::Result<Option<String>> {
    use crate::harness::prompt_catalog::ReviewOutcomeV1;
    if attempt.outcome != Some(ReviewOutcomeV1::BlockingFindings) {
        return Ok(None);
    }
    let path = format!(
        "state/lifecycle_plan_remediations/{}.json",
        attempt.snapshot
    );
    let bytes = match store.read(path) {
        Ok(bytes) => bytes,
        Err(StoreError::Io { source, .. }) if source.kind() == std::io::ErrorKind::NotFound => {
            return Ok(None);
        }
        Err(error) => return Err(error.into()),
    };
    let action: crate::core::lifecycle::PlanRemediationV1 = serde_json::from_slice(&bytes)?;
    action.validate_shape().map_err(anyhow::Error::msg)?;
    anyhow::ensure!(
        action.feature_uid == feature
            && action.snapshot_uid == attempt.snapshot.to_string()
            && action.snapshot_hash == attempt.snapshot_sha256,
        "remediation has a different feature or snapshot"
    );
    if action.review_receipt_uid != attempt.receipt.to_string() {
        return Ok(None);
    }
    Ok(Some(format!("{:x}", Sha256::digest(bytes))))
}

pub(super) fn repair_result(
    store: &PlanningStore,
    feature: &str,
    attempt: &PlanReviewObservation,
) -> anyhow::Result<Option<crate::core::lifecycle::PlanRepairResult>> {
    use crate::core::lifecycle::PlanRepairResult;
    let bytes = match store.read(PlanRepairResult::path(attempt.receipt)) {
        Ok(bytes) => bytes,
        Err(StoreError::Io { source, .. }) if source.kind() == std::io::ErrorKind::NotFound => {
            return Ok(None);
        }
        Err(error) => return Err(error.into()),
    };
    let result: PlanRepairResult = serde_json::from_slice(&bytes)?;
    anyhow::ensure!(
        result.feature_uid.to_string() == feature && result.matches_source(attempt),
        "applied repair does not match the observed feature and reviewer receipt"
    );
    Ok(Some(result))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::artifacts::planning_store::StoreMode;
    use crate::harness::prompt_catalog::ReviewOutcomeV1;

    #[test]
    fn remediation_observation_requires_the_exact_blocking_receipt() {
        let temp = tempfile::tempdir().unwrap();
        let store = PlanningStore::new(Uuid::new_v4(), temp.path(), StoreMode::ManagedLocal);
        let feature = Uuid::new_v4().to_string();
        let mut attempt = PlanReviewObservation {
            snapshot: Uuid::new_v4(),
            snapshot_sha256: "c".repeat(64),
            receipt: Uuid::new_v4(),
            reviewer_run: "review-1".into(),
            recorded_at_ms: 1,
            outcome: Some(ReviewOutcomeV1::BlockingFindings),
            arbitration: false,
        };
        assert_eq!(remediation(&store, &feature, &attempt).unwrap(), None);
        let action = serde_json::json!({
            "schemaVersion": 1, "featureUid": feature, "snapshotUid": attempt.snapshot,
            "snapshotHash": attempt.snapshot_sha256, "reviewReceiptUid": attempt.receipt,
            "dispositions": [{"findingId":"missing-detail","action":{"action":"ask_user","rationale":"Select the expected behavior.","question":"Which behavior should the plan specify?"}}]
        });
        let bytes = serde_json::to_vec(&action).unwrap();
        store
            .atomic_create(
                format!(
                    "state/lifecycle_plan_remediations/{}.json",
                    attempt.snapshot
                ),
                &bytes,
            )
            .unwrap();
        assert_eq!(
            remediation(&store, &feature, &attempt).unwrap(),
            Some(format!("{:x}", Sha256::digest(&bytes)))
        );
        assert!(remediation(&store, &Uuid::new_v4().to_string(), &attempt).is_err());
        attempt.receipt = Uuid::new_v4();
        assert_eq!(remediation(&store, &feature, &attempt).unwrap(), None);
    }
}
