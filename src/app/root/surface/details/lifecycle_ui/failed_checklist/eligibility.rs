use crate::core::lifecycle::{GateActor, GateDecision, TaskPhase, TaskRecord};

pub(super) fn allows_evidence_correction_action(
    view: &crate::ui::task_detail::FailedChecklistView,
) -> bool {
    !view.evidence_correction
        || !view.items.iter().any(|item| {
            item.finding_ids.is_empty()
                && item.instruction.split_whitespace().any(|token| {
                    token
                        .strip_prefix("require-new-rust-test=")
                        .is_some_and(|name| !name.is_empty())
                })
        })
}

pub(super) fn eligible(task: &TaskRecord) -> bool {
    let (Some(plan), Some(grant), Some(review)) = (
        task.corrective_plan.as_ref(),
        task.consolidated_repair.as_ref(),
        task.code_review.as_ref(),
    ) else {
        return false;
    };
    let evidence_correction = plan
        .failed_checklist
        .as_ref()
        .is_some_and(|failed| failed.prior_plan.failed_checklist.is_none());
    task.validate().is_ok()
        && task.phase == TaskPhase::Repairing
        && (plan.failed_checklist.is_none() || evidence_correction)
        && plan.prior_grant.task_uid == task.task_uid
        && plan.decision_uid == grant.direction_decision_uid
        && review.receipt_uid != plan.rejected_receipt_uid
        && task.reviewed_code_head_sha.as_deref() != Some(plan.rejected_head_sha.as_str())
        && task.implementation_sha256.as_deref() != Some(plan.rejected_diff_sha256.as_str())
        && task.reviewed_code_subject_sha256.as_deref()
            != Some(plan.rejected_subject_sha256.as_str())
        && grant.consumed
        && grant.corrective_plan.is_some()
        && task.review_history.len() == task.max_review_history()
        && task.review_history.last() == Some(review)
        && review.actor == GateActor::IndependentReviewer
        && review.decision == GateDecision::ChangesRequested
        && review.subject_uid == task.task_uid
        && review.validate().is_ok()
        && review.recorded_at_unix_ms > grant.direction_created_at_unix_ms
        && task.review_history[..task.review_history.len().saturating_sub(1)]
            .iter()
            .all(|prior| {
                prior.recorded_at_unix_ms < review.recorded_at_unix_ms
                    && prior.receipt_uid != review.receipt_uid
                    && prior.subject_sha256 != review.subject_sha256
                    && prior.reviewer_run_id != review.reviewer_run_id
                    && prior.reviewer_session_id != review.reviewer_session_id
            })
        && review.reviewer_run_id.is_some()
        && review.reviewer_session_id.is_some()
        && task
            .reviewed_code_head_sha
            .as_deref()
            .is_some_and(|sha| sha.len() == 40 && sha.bytes().all(|byte| byte.is_ascii_hexdigit()))
        && task
            .reviewed_code_subject_sha256
            .as_deref()
            .is_some_and(|sha| sha.len() == 64 && sha.bytes().all(|byte| byte.is_ascii_hexdigit()))
        && task.implementation_sha256.as_deref() == Some(review.subject_sha256.as_str())
}
