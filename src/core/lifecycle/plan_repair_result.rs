//! Application-owned evidence of the result of an applied repair.
use super::plan_snapshot::PlanReviewObservation;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PlanRepairResult {
    pub schema_version: u16,
    pub feature_uid: Uuid,
    pub review_receipt_uid: Uuid,
    pub previous_snapshot_uid: Uuid,
    pub previous_snapshot_sha256: String,
    pub result_snapshot_uid: Uuid,
    pub result_snapshot_sha256: String,
    pub existing_review_receipts: Vec<Uuid>,
}

impl PlanRepairResult {
    pub(crate) fn path(receipt: Uuid) -> String {
        format!("state/lifecycle_plan_repair_results/{receipt}.json")
    }

    pub(crate) fn matches_source(&self, attempt: &PlanReviewObservation) -> bool {
        self.schema_version == 1
            && !self.feature_uid.is_nil()
            && self.review_receipt_uid == attempt.receipt
            && self.previous_snapshot_uid == attempt.snapshot
            && self.previous_snapshot_sha256 == attempt.snapshot_sha256
            && !self.result_snapshot_uid.is_nil()
            && self.result_snapshot_uid != attempt.snapshot
            && self.result_snapshot_sha256.len() == 64
            && self
                .result_snapshot_sha256
                .bytes()
                .all(|b| b.is_ascii_hexdigit())
    }

    pub(crate) fn matches_review(&self, review: &PlanReviewObservation) -> bool {
        !review.arbitration
            && self.result_snapshot_uid == review.snapshot
            && self.result_snapshot_sha256 == review.snapshot_sha256
            && self.review_receipt_uid != review.receipt
            && !self.existing_review_receipts.contains(&review.receipt)
    }
}
