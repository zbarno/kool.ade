mod author;
pub(crate) use author::prepare as prepare_author_record;
mod confirmation;
mod hash;
mod model;
mod persistence;
mod readiness;
mod task_goal;
pub(crate) use content::review_evidence_selector;
pub use model::{PlanRequirementV1, PlanSnapshotV1, ReviewEvidenceSelectorV1};
pub(crate) use persistence::recorded_review_decision;
#[cfg(test)]
pub(crate) use persistence::review_change;
pub(crate) use persistence::review_retry_available;
pub(crate) use persistence::review_retry_exhausted;
pub(crate) use persistence::{
    arbitration_change, from_feature_with_author, has_approved_review,
    has_current_user_confirmation, has_user_confirmation, is_persisted, load_persisted,
    plan_review_receipt, record_author, record_change, review_change_with_verdict,
    reviewed_snapshot, user_confirmation_change, user_confirmation_receipt,
};
pub(crate) use persistence::{latest_plan_arbitration, plan_review_verdict};
pub(crate) use readiness::require_current_readiness;
pub(crate) use task_goal::{prepare as prepare_task_goal, workflow_task_intent};

pub(crate) fn current_readiness(
    store: &crate::artifacts::planning_store::PlanningStore,
    snapshot: &PlanSnapshotV1,
) -> Result<(), String> {
    require_current_readiness(store, snapshot).map(|_| ())
}

/// Prevent this runtime from issuing fresh receipts when a plan selects
/// evidence that it can preserve and read but cannot collect.
pub(crate) fn require_supported_review_evidence_issuance(
    snapshot: &PlanSnapshotV1,
) -> Result<(), String> {
    if snapshot.review_evidence.is_some() {
        return Err("this plan selects sealed-workspace-byte-integrity-v1 review evidence, which this runtime can read from existing receipts but cannot collect for a new review; use a compatible runtime capable of collecting the selected evidence before issuing a new review or arbitration receipt".into());
    }
    Ok(())
}

pub(crate) fn confirmed_product_spec_hash(
    receipt: &crate::core::lifecycle::GateReceipt,
) -> Option<&str> {
    confirmation::confirmed_product_spec_hash(receipt)
}
mod content;
mod store;
#[cfg(test)]
use content::snapshot_uid;
pub use store::PlanReviewObservation;
pub(crate) use store::observations as review_observations;

#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PlanAuthorProvenanceV1 {
    pub feature_uid: String,
    pub approval_contract_sha256: String,
    pub author_run_id: String,
    pub author_session_id: String,
}

#[cfg(test)]
#[path = "plan_snapshot/tests.rs"]
mod tests;

impl PlanAuthorProvenanceV1 {
    pub(crate) fn for_feature(
        markdown: &str,
        run_id: &str,
        session_id: &str,
    ) -> anyhow::Result<Self> {
        use sha2::Digest;
        let identity = crate::domain::ArtifactIdentity::from_markdown(markdown)?
            .ok_or_else(|| anyhow::anyhow!("Compared feature has no stable identity"))?;
        let contract = crate::core::workflow::feature_contract(markdown);
        Ok(Self {
            feature_uid: identity.uid,
            approval_contract_sha256: format!("{:x}", sha2::Sha256::digest(contract.as_bytes())),
            author_run_id: run_id.into(),
            author_session_id: session_id.into(),
        })
    }
}
