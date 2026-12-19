use crate::core::lifecycle::{ConsolidatedRepairAuthorizationV1, CorrectivePlanV1, TaskRecord};

use super::FailedChecklistEvidence;

pub(super) fn prior_evidence_plan<'a>(
    task: &'a TaskRecord,
    active_plan: &'a CorrectivePlanV1,
    current_authorization: &'a ConsolidatedRepairAuthorizationV1,
) -> anyhow::Result<(&'a CorrectivePlanV1, &'a ConsolidatedRepairAuthorizationV1)> {
    if let Some(failed) = active_plan.failed_checklist.as_ref() {
        let latest = task
            .review_history
            .last()
            .ok_or_else(|| super::invalid_state("adopted-checklist-latest-review"))?;
        let is_saved_rejection = failed.rejected_receipt_uid == latest.receipt_uid
            && failed.rejected_head_sha == active_plan.rejected_head_sha
            && failed.rejected_diff_sha256 == latest.subject_sha256
            && failed.rejected_subject_sha256 == active_plan.rejected_subject_sha256;
        if current_authorization.consumed && !is_saved_rejection {
            anyhow::ensure!(
                latest.receipt_uid != active_plan.rejected_receipt_uid
                    && latest.subject_sha256 != active_plan.rejected_diff_sha256
                    && task.reviewed_code_head_sha.as_deref()
                        != Some(active_plan.rejected_head_sha.as_str())
                    && failed.prior_plan.failed_checklist.is_none(),
                "invalid fresh rejection after consumed checklist grant"
            );
            return Ok((active_plan, current_authorization));
        }
        anyhow::ensure!(
            !current_authorization.consumed
                && is_saved_rejection
                && failed.rejected_receipt_uid == latest.receipt_uid
                && failed.rejected_receipt_uid == active_plan.rejected_receipt_uid
                && failed.rejected_head_sha == active_plan.rejected_head_sha
                && failed.rejected_diff_sha256 == latest.subject_sha256
                && failed.rejected_diff_sha256 == active_plan.rejected_diff_sha256
                && failed.rejected_subject_sha256 == active_plan.rejected_subject_sha256,
            "invalid adopted checklist rejection"
        );
        let prior_plan = failed.prior_plan.as_ref();
        let prior_authorization = &active_plan.prior_grant;
        anyhow::ensure!(
            prior_authorization.consumed
                && prior_plan
                    .failed_checklist
                    .as_ref()
                    .is_none_or(|previous| { previous.prior_plan.failed_checklist.is_none() }),
            "invalid prior recovery"
        );
        Ok((prior_plan, prior_authorization))
    } else {
        super::ensure_state(
            current_authorization.consumed,
            "current-repair-authorization-consumed",
        )?;
        Ok((active_plan, current_authorization))
    }
}

pub(super) fn verify_active_evidence(
    active_plan: &CorrectivePlanV1,
    evidence: &FailedChecklistEvidence,
) -> anyhow::Result<()> {
    let Some(failed) = active_plan.failed_checklist.as_ref() else {
        return Ok(());
    };
    let mut expected_pairs = failed
        .bindings
        .iter()
        .map(|binding| (binding.finding_id.clone(), binding.prior_item_uid.clone()))
        .collect::<Vec<_>>();
    expected_pairs.sort();
    anyhow::ensure!(
        evidence.review_sha256 == failed.review_receipt_sha256 && evidence.pairs == expected_pairs,
        "adopted checklist no longer matches its proof"
    );
    Ok(())
}
