use super::*;
use crate::harness::prompt_catalog::ReviewOutcomeV1;
use uuid::Uuid;

/// Evidence from a completed independent review. Observing a receipt never advances a gate.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PlanReviewObservation {
    pub snapshot: Uuid,
    pub snapshot_sha256: String,
    pub receipt: Uuid,
    pub reviewer_run: String,
    pub recorded_at_ms: u64,
    pub outcome: Option<ReviewOutcomeV1>,
    pub arbitration: bool,
}

pub(crate) fn observations(
    store: &PlanningStore,
    snapshot: &PlanSnapshotV1,
) -> Result<Vec<PlanReviewObservation>, StoreError> {
    snapshot.validate().map_err(StoreError::MalformedState)?;
    let Some(record) = read_review(store, &review_path(snapshot), snapshot)? else {
        return Ok(Vec::new());
    };
    let mut result = Vec::new();
    let mut push = |receipt: GateReceipt, outcome, arbitration| -> Result<(), StoreError> {
        let parse =
            |id: &str| Uuid::parse_str(id).map_err(|e| StoreError::MalformedState(e.to_string()));
        result.push(PlanReviewObservation {
            snapshot: parse(&receipt.subject_uid)?,
            snapshot_sha256: receipt.subject_sha256,
            receipt: parse(&receipt.receipt_uid)?,
            reviewer_run: receipt
                .reviewer_run_id
                .ok_or_else(|| StoreError::MalformedState("review receipt lacks its run".into()))?,
            recorded_at_ms: receipt.recorded_at_unix_ms,
            outcome,
            arbitration,
        });
        Ok(())
    };
    for attempt in record.attempts {
        push(
            attempt.receipt,
            attempt.verdict.and_then(|v| v.outcome),
            false,
        )?;
    }
    push(
        record.receipt,
        record.verdict.and_then(|v| v.outcome),
        false,
    )?;
    for arbitration in record.arbitrations {
        push(arbitration.receipt, arbitration.verdict.outcome, true)?;
    }
    Ok(result)
}
