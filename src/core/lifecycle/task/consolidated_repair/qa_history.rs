use crate::core::lifecycle::types::{GateActor, GateDecision};

use super::super::{MAX_REPAIR_ATTEMPTS, MAX_REVIEW_ATTEMPTS, TaskRecord};

pub(super) fn qa_repair_was_authorized_after_correction(task: &TaskRecord) -> bool {
    let Some(qa) = task.qa_correction_authorization.as_ref() else {
        return false;
    };
    let Some(repair) = task.consolidated_repair.as_ref() else {
        return false;
    };
    let Some(qa_review) = task.review_history.get(MAX_REVIEW_ATTEMPTS - 1) else {
        return false;
    };
    let history = &task.review_history;
    if history.len() <= MAX_REVIEW_ATTEMPTS
        || history.len() > task.max_review_history()
        || qa_review.receipt_uid != qa.review_receipt_uid
        || qa_review.decision != GateDecision::Approved
        || qa_review.subject_sha256 != qa.reviewed_diff_sha256
    {
        return false;
    }

    let post = &history[MAX_REVIEW_ATTEMPTS..];
    let k = post.len();
    if k < 2 {
        return false;
    }
    let Some(latest) = post.last() else {
        return false;
    };
    let reviewed = task.code_review.as_ref() == Some(latest);
    let in_flight = task.code_review.is_none();
    let attempts = task.repair_attempts as usize;

    const BASE: usize = MAX_REVIEW_ATTEMPTS - 1 - MAX_REPAIR_ATTEMPTS as usize;

    if repair.authorized_at_revision <= qa.authorized_at_revision
        || (!reviewed && !in_flight)
        || (reviewed && attempts != MAX_REVIEW_ATTEMPTS - 2 + k)
        || (in_flight && attempts != MAX_REVIEW_ATTEMPTS - 1 + k)
        || post.iter().any(|receipt| {
            receipt.actor != GateActor::IndependentReviewer
                || (receipt.decision != GateDecision::ChangesRequested
                    && !(reviewed
                        && receipt == latest
                        && receipt.decision == GateDecision::Approved))
        })
    {
        return false;
    }

    if reviewed && task.implementation_sha256.as_deref() != Some(latest.subject_sha256.as_str()) {
        return false;
    }

    let bound_index = if repair.review_receipt_uid == latest.receipt_uid {
        k - 1
    } else if reviewed && repair.consumed {
        k - 2
    } else {
        return false;
    };
    let Some(bound) = post.get(bound_index) else {
        return false;
    };
    let Some(prefix) = history.get(..MAX_REVIEW_ATTEMPTS - 1) else {
        return false;
    };
    let mut next_position = 0;
    for binding in repair.prior_review_bindings.iter().take(BASE) {
        let Some(relative_position) = prefix[next_position..]
            .iter()
            .position(|receipt| receipt.receipt_uid == binding.review_receipt_uid)
        else {
            return false;
        };
        let position = next_position + relative_position;
        let receipt = &prefix[position];
        if binding.review_diff_sha256 != receipt.subject_sha256 {
            return false;
        }
        next_position = position + 1;
    }
    if bound.decision != GateDecision::ChangesRequested
        || bound.receipt_uid != repair.review_receipt_uid
        || bound.subject_sha256 != repair.review_diff_sha256
        || repair.prior_review_bindings.len() != BASE + bound_index
        || post[..bound_index]
            .iter()
            .any(|receipt| receipt.decision != GateDecision::ChangesRequested)
        || repair.prior_review_bindings[BASE..]
            .iter()
            .zip(&post[..bound_index])
            .any(|(binding, receipt)| {
                binding.review_receipt_uid != receipt.receipt_uid
                    || binding.review_diff_sha256 != receipt.subject_sha256
            })
    {
        return false;
    }

    if !reviewed && (!repair.consumed || latest.decision != GateDecision::ChangesRequested) {
        return false;
    }
    if !reviewer_run_and_session_are_fresh(qa_review, post) {
        return false;
    }
    if reviewed {
        let Some(head) = task.reviewed_code_head_sha.as_deref() else {
            return false;
        };
        let Some(subject) = task.reviewed_code_subject_sha256.as_deref() else {
            return false;
        };
        let latest_is_bound = bound_index + 1 == k;
        if latest.subject_sha256 == qa.reviewed_diff_sha256
            || head == qa.reviewed_head_sha
            || subject == qa.review_subject_sha256
            || repair.prior_review_bindings.iter().any(|binding| {
                latest.subject_sha256 == binding.review_diff_sha256
                    || subject == binding.review_subject_sha256
                    || head == binding.reviewed_head_sha
            })
            || if latest_is_bound {
                latest.subject_sha256 != repair.review_diff_sha256
                    || head != repair.reviewed_head_sha
                    || subject != repair.review_subject_sha256
            } else {
                latest.subject_sha256 == repair.review_diff_sha256
                    || head == repair.reviewed_head_sha
                    || subject == repair.review_subject_sha256
            }
        {
            return false;
        }
    }
    true
}

fn reviewer_run_and_session_are_fresh(
    qa_review: &crate::core::lifecycle::types::GateReceipt,
    post: &[crate::core::lifecycle::types::GateReceipt],
) -> bool {
    let mut receipts = vec![qa_review];
    receipts.extend(post);
    for (index, receipt) in receipts.iter().enumerate() {
        if receipts[..index].iter().any(|prior| {
            prior.reviewer_run_id == receipt.reviewer_run_id
                || prior.reviewer_session_id == receipt.reviewer_session_id
        }) {
            return false;
        }
    }
    true
}
