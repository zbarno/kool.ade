use super::*;

pub(super) struct FreshCorrectiveReviewContext<'a> {
    pub(super) receipt: &'a super::super::super::CodeReviewReceiptV1,
    pub(super) lifecycle_task: Option<&'a crate::core::lifecycle::TaskRecord>,
    pub(super) feature_uid: &'a str,
    pub(super) base_sha: &'a str,
    pub(super) head_sha: &'a str,
    pub(super) diff_hash: &'a str,
    pub(super) subject_hash: &'a str,
    pub(super) requirements: &'a [String],
    pub(super) checklist_requirement_ids: Option<&'a [String]>,
    pub(super) evidence_ids: &'a HashSet<String>,
    pub(super) has_application_verification: bool,
}

pub(super) fn fresh_corrective_review_is_authorized(
    context: FreshCorrectiveReviewContext<'_>,
) -> bool {
    let FreshCorrectiveReviewContext {
        receipt,
        lifecycle_task,
        feature_uid,
        base_sha,
        head_sha,
        diff_hash,
        subject_hash,
        requirements,
        checklist_requirement_ids,
        evidence_ids,
        has_application_verification,
    } = context;
    let Some(task) = lifecycle_task else {
        return false;
    };
    let (Some(plan), Some(grant)) = (
        task.corrective_plan.as_ref(),
        task.consolidated_repair.as_ref(),
    ) else {
        return false;
    };
    let Some(checklist_ids) = checklist_requirement_ids else {
        return false;
    };
    let current_checklist_is_complete = !checklist_ids.is_empty()
        && checklist_ids.iter().all(|id| requirements.contains(id))
        && evidence_ids.contains("validated-repair-checklist-v1")
        && has_application_verification
        && evidence_ids.contains("application-verification-results-v1");
    let Some(rejected_gate) = task
        .review_history
        .iter()
        .find(|gate| gate.receipt_uid == plan.rejected_receipt_uid)
    else {
        return false;
    };
    let rejected_review_is_authentic = task.planning_item_uid.as_deref()
        == Some(receipt.task_uid.as_str())
        && receipt.feature_uid == feature_uid
        && receipt.base_sha == base_sha
        && receipt.head_sha == plan.rejected_head_sha
        && receipt.diff_hash == plan.rejected_diff_sha256
        && receipt.subject_hash == plan.rejected_subject_sha256
        && receipt.diff_hash == rejected_gate.subject_sha256
        && rejected_gate.actor == crate::core::lifecycle::GateActor::IndependentReviewer
        && rejected_gate.decision == crate::core::lifecycle::GateDecision::ChangesRequested
        && rejected_gate.subject_uid == task.task_uid
        && rejected_gate
            .prompt_role()
            .is_some_and(crate::harness::prompt_catalog::PromptRole::is_scoped_code_reviewer)
        && rejected_gate.reviewer_run_id.as_deref() == Some(receipt.reviewer_run_id.as_str())
        && rejected_gate.reviewer_session_id.as_deref()
            == Some(receipt.reviewer_session_id.as_str())
        && rejected_gate.author_run_id.as_deref() == Some(receipt.author_run_id.as_str())
        && rejected_gate.author_session_id.as_deref() == Some(receipt.author_session_id.as_str())
        && !receipt.verdict.pass
        && receipt.verdict.outcome
            == Some(crate::harness::prompt_catalog::ReviewOutcomeV1::BlockingFindings)
        && !receipt.verdict.findings.is_empty();
    current_checklist_is_complete
        && rejected_review_is_authentic
        && task.validate().is_ok()
        && task.phase == crate::core::lifecycle::TaskPhase::ReReview
        && task.approved_plan_sha256 == plan.approved_plan_sha256
        && grant.task_uid == task.task_uid
        && grant.approved_plan_sha256 == plan.approved_plan_sha256
        && grant.consumed
        && grant.corrective_plan.is_some()
        && plan.rejected_receipt_uid == rejected_gate.receipt_uid
        && corrective_review_subject_is_fresh(receipt, plan, head_sha, diff_hash, subject_hash)
        && task.reviewed_code_head_sha.is_none()
        && task.reviewed_code_subject_sha256.is_none()
        && task.implementation_sha256.as_deref() == Some(diff_hash)
}

pub(super) fn corrective_review_subject_is_fresh(
    receipt: &super::super::super::CodeReviewReceiptV1,
    plan: &crate::core::lifecycle::CorrectivePlanV1,
    head_sha: &str,
    diff_hash: &str,
    subject_hash: &str,
) -> bool {
    receipt.head_sha == plan.rejected_head_sha
        && receipt.diff_hash == plan.rejected_diff_sha256
        && receipt.subject_hash == plan.rejected_subject_sha256
        && plan.rejected_head_sha != head_sha
        && plan.rejected_diff_sha256 != diff_hash
        && plan.rejected_subject_sha256 != subject_hash
}

#[cfg(test)]
#[path = "corrective_tests.rs"]
mod tests;
