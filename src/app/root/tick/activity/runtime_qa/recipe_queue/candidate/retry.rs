use super::*;

pub(super) fn qa_state_allows_legacy_test_retry(
    qa: Option<&crate::core::lifecycle::QaExecutionStateV1>,
) -> bool {
    qa.is_some_and(|qa| {
        qa.status == crate::core::lifecycle::QaExecutionStatusV1::Blocked && qa.request.is_none()
    })
}

pub(super) fn legacy_ambiguous_test_receipt<'a>(
    target: &AppTargetV1,
    receipts: &'a [RuntimeReceiptV1],
    source_sha: &str,
) -> Option<&'a RuntimeReceiptV1> {
    // Executor retry dispatch runs the complete target test set atomically;
    // only a single-test target can safely retry one receipt in isolation.
    if target.test_recipe_refs.len() != 1 {
        return None;
    }
    let build_id = target.build_recipe_ref.as_deref()?;
    let build = latest_receipt(
        receipts,
        RuntimeOperation::Build,
        &target.target_id,
        source_sha,
        build_id,
    )?;
    if build.state != RuntimeReceiptState::Passed || build.exit_code != Some(0) {
        return None;
    }
    let mut ambiguous = None;
    for recipe_id in &target.test_recipe_refs {
        let mut attempts = receipts
            .iter()
            .filter(|receipt| {
                receipt.operation == RuntimeOperation::Test
                    && receipt.target_id == target.target_id
                    && receipt.source_sha == source_sha
                    && receipt.recipe_id.as_deref() == Some(recipe_id.as_str())
            })
            .collect::<Vec<_>>();
        attempts.sort_by_key(|receipt| (receipt.observed_at_unix_ms, receipt.receipt_id.as_str()));
        let latest = attempts.last().copied()?;
        if latest.state == RuntimeReceiptState::Passed && latest.exit_code == Some(0) {
            continue;
        }
        if latest.state != RuntimeReceiptState::Failed
            || latest.exit_code.is_some()
            || latest.log_reference.is_some()
            || !(attempts.len() == 1
                || (attempts.len() == 2
                    && attempts[0].state == RuntimeReceiptState::Running
                    && attempts[0].exit_code.is_none()
                    && attempts[0].log_reference.is_none()))
            || ambiguous.is_some()
        {
            return None;
        }
        ambiguous = Some(latest);
    }
    ambiguous
}

#[cfg(test)]
#[path = "retry_tests.rs"]
mod tests;
