use super::*;

pub(in crate::core::implementation::lifecycle) fn saved_candidate_authorized(
    planning_store: &PlanningStore,
    task: &crate::core::lifecycle::TaskRecord,
    state: &Implementation,
    policy_latest_uid: Option<&str>,
    validated_direction: Option<&crate::core::planning_work::TaskDecisionRecordV1>,
) -> anyhow::Result<bool> {
    super::authorized_inner(
        planning_store,
        task,
        state,
        policy_latest_uid,
        validated_direction,
        true,
    )
}

pub(super) fn recovered_review_state_matches(
    task: &crate::core::lifecycle::TaskRecord,
    authorization: &crate::core::lifecycle::ConsolidatedRepairAuthorizationV1,
) -> bool {
    authorization.consumed
        && matches!(
            task.phase,
            crate::core::lifecycle::TaskPhase::Repairing
                | crate::core::lifecycle::TaskPhase::Running
        )
        && task
            .review_history
            .last()
            .is_some_and(|review| rejected_review_matches(review, authorization))
        && match task.phase {
            crate::core::lifecycle::TaskPhase::Repairing => {
                task.reviewed_code_head_sha.as_deref()
                    == Some(authorization.reviewed_head_sha.as_str())
                    && task.reviewed_code_subject_sha256.as_deref()
                        == Some(authorization.review_subject_sha256.as_str())
                    && task
                        .code_review
                        .as_ref()
                        .is_some_and(|review| rejected_review_matches(review, authorization))
            }
            crate::core::lifecycle::TaskPhase::Running => {
                task.repair_attempts > 3
                    && task.code_review.is_none()
                    && task.reviewed_code_head_sha.is_none()
                    && task.reviewed_code_subject_sha256.is_none()
            }
            _ => false,
        }
}

pub(super) fn rejected_review_matches(
    review: &crate::core::lifecycle::GateReceipt,
    authorization: &crate::core::lifecycle::ConsolidatedRepairAuthorizationV1,
) -> bool {
    review.receipt_uid == authorization.review_receipt_uid
        && review.subject_uid == authorization.task_uid
        && review.subject_sha256 == authorization.review_diff_sha256
        && review.decision == crate::core::lifecycle::GateDecision::ChangesRequested
        && review.actor == crate::core::lifecycle::GateActor::IndependentReviewer
}
