use super::TaskRecord;

pub(super) fn exercise(task: &TaskRecord, proposal: &crate::core::lifecycle::CorrectivePlanV1) {
    let failed = proposal.failed_checklist.as_ref().unwrap();
    let mut tied_historical_receipts = task.clone();
    for index in 0..2 {
        assert_ne!(
            tied_historical_receipts.review_history[index].receipt_uid,
            failed.rejected_receipt_uid
        );
        assert_ne!(
            tied_historical_receipts.review_history[index].receipt_uid,
            failed.prior_plan.rejected_receipt_uid
        );
    }
    tied_historical_receipts.review_history[1].recorded_at_unix_ms =
        tied_historical_receipts.review_history[0].recorded_at_unix_ms;
    assert!(tied_historical_receipts.failed_checklist_is_anchored_for_test(proposal));
}
