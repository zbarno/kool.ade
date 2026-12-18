use super::{
    ConsolidatedRepairAuthorizationV1, ConsolidatedRepairReviewBindingV1, MAX_REPAIR_ATTEMPTS,
    MAX_REVIEW_ATTEMPTS, TaskPhase, TaskRecord,
};
use crate::core::lifecycle::types::{GateActor, GateDecision, is_sha256, is_uuid};

impl TaskRecord {
    pub fn can_receive_consolidated_repair_approval(&self) -> bool {
        self.phase == TaskPhase::Repairing
            && self.review_history.len() < self.max_review_history()
            && self.qa_correction_authorization.as_ref().is_none_or(|qa| {
                self.has_active_qa_correction()
                    && self.review_history.len() == MAX_REVIEW_ATTEMPTS + 1
                    && self.repair_attempts as usize == MAX_REVIEW_ATTEMPTS - 1
                    && self
                        .review_history
                        .get(MAX_REVIEW_ATTEMPTS - 1)
                        .is_some_and(|review| {
                            review.receipt_uid == qa.review_receipt_uid
                                && review.decision == GateDecision::Approved
                        })
                    && self
                        .review_history
                        .last()
                        .is_some_and(|review| review.decision == GateDecision::ChangesRequested)
            })
            && (self.consolidated_repair.is_none() && self.repair_attempts == MAX_REPAIR_ATTEMPTS
                || self
                    .consolidated_repair
                    .as_ref()
                    .is_some_and(|authorization| {
                        authorization.consumed
                            && self.repair_attempts > MAX_REPAIR_ATTEMPTS
                            && self.reviewed_code_subject_sha256.as_deref()
                                != Some(authorization.review_subject_sha256.as_str())
                            && self.reviewed_code_head_sha.as_deref()
                                != Some(authorization.reviewed_head_sha.as_str())
                            && self.implementation_sha256.as_deref()
                                != Some(authorization.review_diff_sha256.as_str())
                            && self.code_review.as_ref().is_some_and(|receipt| {
                                receipt.decision == GateDecision::ChangesRequested
                                    && receipt.actor == GateActor::IndependentReviewer
                                    && Some(receipt.receipt_uid.as_str())
                                        != Some(authorization.review_receipt_uid.as_str())
                            })
                            && authorization.prior_review_bindings.iter().all(|binding| {
                                binding.review_receipt_uid
                                    != self
                                        .code_review
                                        .as_ref()
                                        .map(|receipt| receipt.receipt_uid.as_str())
                                        .unwrap_or_default()
                                    && binding.review_subject_sha256
                                        != self
                                            .reviewed_code_subject_sha256
                                            .clone()
                                            .unwrap_or_default()
                                    && binding.review_diff_sha256
                                        != self.implementation_sha256.clone().unwrap_or_default()
                                    && binding.reviewed_head_sha
                                        != self.reviewed_code_head_sha.clone().unwrap_or_default()
                            })
                    }))
    }
    pub fn can_dispatch_consolidated_repair(
        &self,
        subject: &str,
        head: &str,
        claimed: bool,
    ) -> bool {
        let Some(authorization) = self.consolidated_repair.as_ref() else {
            return false;
        };
        self.phase == TaskPhase::Repairing
            && self.repair_attempts >= MAX_REPAIR_ATTEMPTS
            && self.review_history.len() < self.max_review_history()
            && authorization.consumed == claimed
            && authorization.review_subject_sha256 == subject
            && authorization.reviewed_head_sha == head
            && authorization.task_uid == self.task_uid
            && authorization.approved_plan_sha256 == self.approved_plan_sha256
            && authorization.review_diff_sha256
                == self.implementation_sha256.clone().unwrap_or_default()
            && self.reviewed_code_subject_sha256.as_deref() == Some(subject)
            && self.reviewed_code_head_sha.as_deref() == Some(head)
            && self.code_review.as_ref().is_some_and(|review| {
                review.receipt_uid == authorization.review_receipt_uid
                    && review.subject_sha256 == authorization.review_diff_sha256
                    && review.actor == GateActor::IndependentReviewer
                    && review.decision == GateDecision::ChangesRequested
            })
    }

    pub fn can_begin_consolidated_repair(&self) -> bool {
        self.phase == TaskPhase::Repairing
            && self.repair_attempts >= MAX_REPAIR_ATTEMPTS
            && (self.repair_attempts as usize)
                < MAX_REVIEW_ATTEMPTS - 1 + usize::from(self.qa_correction_authorization.is_some())
            && self.review_history.len() < self.max_review_history()
            && self
                .consolidated_repair
                .as_ref()
                .is_some_and(|authorization| {
                    authorization.consumed
                        && authorization.task_uid == self.task_uid
                        && authorization.approved_plan_sha256 == self.approved_plan_sha256
                        && self.implementation_sha256.as_deref()
                            == Some(authorization.review_diff_sha256.as_str())
                        && self.reviewed_code_subject_sha256.as_deref()
                            == Some(authorization.review_subject_sha256.as_str())
                        && self.reviewed_code_head_sha.as_deref()
                            == Some(authorization.reviewed_head_sha.as_str())
                        && self.code_review.as_ref().is_some_and(|receipt| {
                            receipt.receipt_uid == authorization.review_receipt_uid
                                && receipt.subject_uid == self.task_uid
                                && receipt.subject_sha256 == authorization.review_diff_sha256
                                && receipt.decision == GateDecision::ChangesRequested
                                && receipt.actor == GateActor::IndependentReviewer
                        })
                })
    }

    pub fn can_authorize_consolidated_repair(
        &self,
        authorization: &super::super::ConsolidatedRepairAuthorizationV1,
    ) -> bool {
        let qa_extra_approval = self.qa_correction_authorization.as_ref().is_none_or(|qa| {
            self.has_active_qa_correction()
                && self.review_history.len() == MAX_REVIEW_ATTEMPTS + 1
                && self.repair_attempts as usize == MAX_REVIEW_ATTEMPTS - 1
                && self
                    .review_history
                    .get(MAX_REVIEW_ATTEMPTS - 1)
                    .is_some_and(|review| {
                        review.receipt_uid == qa.review_receipt_uid
                            && review.decision == GateDecision::Approved
                    })
                && authorization.authorized_at_revision > qa.authorized_at_revision
        });
        let first = self.consolidated_repair.is_none()
            && self.repair_attempts == MAX_REPAIR_ATTEMPTS
            && authorization.prior_review_bindings.is_empty();
        let continuation = self.consolidated_repair.as_ref().is_some_and(|prior| {
            let mut expected = prior.prior_review_bindings.clone();
            expected.push(ConsolidatedRepairReviewBindingV1 {
                review_receipt_uid: prior.review_receipt_uid.clone(),
                review_subject_sha256: prior.review_subject_sha256.clone(),
                review_diff_sha256: prior.review_diff_sha256.clone(),
                reviewed_head_sha: prior.reviewed_head_sha.clone(),
            });
            prior.consumed
                && self.repair_attempts > MAX_REPAIR_ATTEMPTS
                && self.review_history.len() < self.max_review_history()
                && authorization.prior_review_bindings == expected
                && authorization.direction_decision_uid != prior.direction_decision_uid
                && authorization.source_message_id != prior.source_message_id
                && authorization.direction_revision > prior.direction_revision
                && authorization.review_receipt_uid != prior.review_receipt_uid
                && authorization.review_subject_sha256 != prior.review_subject_sha256
                && authorization.review_diff_sha256 != prior.review_diff_sha256
                && authorization.reviewed_head_sha != prior.reviewed_head_sha
                && authorization.prior_review_bindings.iter().all(|binding| {
                    authorization.review_receipt_uid != binding.review_receipt_uid
                        && authorization.review_subject_sha256 != binding.review_subject_sha256
                        && authorization.review_diff_sha256 != binding.review_diff_sha256
                        && authorization.reviewed_head_sha != binding.reviewed_head_sha
                })
        });
        qa_extra_approval
            && (first || continuation)
            && self.valid_consolidated_repair_authorization(authorization)
    }

    pub fn max_review_history(&self) -> usize {
        MAX_REVIEW_ATTEMPTS + 2 * usize::from(self.qa_correction_authorization.is_some())
    }

    pub fn has_active_qa_correction(&self) -> bool {
        self.qa_correction_authorization.as_ref().is_some_and(|qa| {
            self.consolidated_repair
                .as_ref()
                .is_none_or(|repair| repair.authorized_at_revision <= qa.authorized_at_revision)
        })
    }

    pub(super) fn qa_repair_was_authorized_after_correction(&self) -> bool {
        self.qa_correction_authorization.as_ref().is_some_and(|qa| {
            self.consolidated_repair.as_ref().is_some_and(|repair| {
                repair.consumed
                    && repair.authorized_at_revision > qa.authorized_at_revision
                    && self.repair_attempts as usize == MAX_REVIEW_ATTEMPTS
                    && self.review_history.len() == MAX_REVIEW_ATTEMPTS + 2
                    && self
                        .review_history
                        .get(MAX_REVIEW_ATTEMPTS)
                        .is_some_and(|review| {
                            review.receipt_uid == repair.review_receipt_uid
                                && review.decision == GateDecision::ChangesRequested
                                && review.subject_sha256 == repair.review_diff_sha256
                        })
                    && self
                        .review_history
                        .get(MAX_REVIEW_ATTEMPTS - 1)
                        .is_some_and(|review| {
                            review.receipt_uid == qa.review_receipt_uid
                                && review.decision == GateDecision::Approved
                        })
                    && self
                        .review_history
                        .get(MAX_REVIEW_ATTEMPTS + 1)
                        .is_some_and(|final_review| {
                            self.code_review.as_ref() == Some(final_review)
                                && self.implementation_sha256.as_ref()
                                    == Some(&final_review.subject_sha256)
                                && self.review_history.get(MAX_REVIEW_ATTEMPTS).is_some_and(
                                    |repair_review| {
                                        final_review.reviewer_run_id.as_deref()
                                            != repair_review.reviewer_run_id.as_deref()
                                            && final_review.reviewer_session_id.as_deref()
                                                != repair_review.reviewer_session_id.as_deref()
                                    },
                                )
                                && final_review.subject_sha256 != qa.reviewed_diff_sha256
                                && final_review.subject_sha256 != repair.review_diff_sha256
                                && self.reviewed_code_head_sha.as_ref().is_some_and(|head| {
                                    head != &repair.reviewed_head_sha
                                        && head != &qa.reviewed_head_sha
                                        && repair
                                            .prior_review_bindings
                                            .iter()
                                            .all(|prior| head != &prior.reviewed_head_sha)
                                })
                                && self.reviewed_code_subject_sha256.as_ref().is_some_and(
                                    |subject| {
                                        subject != &repair.review_subject_sha256
                                            && subject != &qa.review_subject_sha256
                                            && repair.prior_review_bindings.iter().all(|prior| {
                                                subject != &prior.review_subject_sha256
                                            })
                                    },
                                )
                                && repair.prior_review_bindings.iter().all(|prior| {
                                    final_review.subject_sha256 != prior.review_diff_sha256
                                })
                        })
            })
        })
    }

    pub(super) fn valid_consolidated_repair_authorization(
        &self,
        authorization: &super::super::ConsolidatedRepairAuthorizationV1,
    ) -> bool {
        authorization.task_uid == self.task_uid
            && authorization.approved_plan_sha256 == self.approved_plan_sha256
            && authorization.direction_revision > 0
            && authorization.direction_created_at_unix_ms
                > self
                    .code_review
                    .as_ref()
                    .map(|receipt| receipt.recorded_at_unix_ms)
                    .unwrap_or(u64::MAX)
            && authorization.authorized_at_revision == self.revision
            && crate::core::lifecycle::types::is_uuid(&authorization.direction_decision_uid)
            && !authorization.source_message_id.trim().is_empty()
            && authorization.source_message_id.len() <= 128
            && crate::core::lifecycle::types::is_sha256(&authorization.source_context_sha256)
            && crate::core::lifecycle::types::is_sha256(&authorization.direction_sha256)
            && crate::core::lifecycle::types::is_uuid(&authorization.review_receipt_uid)
            && crate::core::lifecycle::types::is_sha256(&authorization.review_subject_sha256)
            && crate::core::lifecycle::types::is_sha256(&authorization.review_diff_sha256)
            && crate::core::lifecycle::types::is_git_oid(&authorization.reviewed_head_sha)
            && !authorization.blocking_finding_ids.is_empty()
            && authorization.blocking_finding_ids.len() <= 128
            && authorization
                .blocking_finding_ids
                .iter()
                .all(|id| !id.trim().is_empty() && id.len() <= 128 && !id.contains('\0'))
            && authorization
                .blocking_finding_ids
                .iter()
                .enumerate()
                .all(|(i, id)| !authorization.blocking_finding_ids[..i].contains(id))
            && !authorization.consumed
            && self.implementation_sha256.as_deref()
                == Some(authorization.review_diff_sha256.as_str())
            && self.reviewed_code_subject_sha256.as_deref()
                == Some(authorization.review_subject_sha256.as_str())
            && self.reviewed_code_head_sha.as_deref()
                == Some(authorization.reviewed_head_sha.as_str())
            && self.code_review.as_ref().is_some_and(|receipt| {
                receipt.receipt_uid == authorization.review_receipt_uid
                    && receipt.actor == GateActor::IndependentReviewer
                    && receipt.decision == GateDecision::ChangesRequested
                    && receipt.subject_sha256 == authorization.review_diff_sha256
                    && receipt.subject_uid == self.task_uid
            })
            && self
                .review_history
                .last()
                .is_some_and(|receipt| receipt.receipt_uid == authorization.review_receipt_uid)
            && authorization.prior_review_bindings.iter().all(|binding| {
                is_uuid(&binding.review_receipt_uid)
                    && is_sha256(&binding.review_subject_sha256)
                    && is_sha256(&binding.review_diff_sha256)
                    && crate::core::lifecycle::types::is_git_oid(&binding.reviewed_head_sha)
            })
            && authorization
                .prior_review_bindings
                .iter()
                .enumerate()
                .all(|(i, binding)| {
                    authorization.prior_review_bindings[..i]
                        .iter()
                        .all(|prior| {
                            prior.review_receipt_uid != binding.review_receipt_uid
                                && prior.review_subject_sha256 != binding.review_subject_sha256
                                && prior.reviewed_head_sha != binding.reviewed_head_sha
                        })
                })
    }

    pub(super) fn valid_saved_consolidated_repair_history(
        &self,
        authorization: &ConsolidatedRepairAuthorizationV1,
    ) -> bool {
        let prior = &authorization.prior_review_bindings;
        let attempts = self.repair_attempts as usize;
        let base_attempts = MAX_REPAIR_ATTEMPTS as usize + prior.len();
        let review_binding_matches = self.code_review.as_ref().is_some_and(|review| {
            review.receipt_uid == authorization.review_receipt_uid
                && review.subject_uid == self.task_uid
                && review.subject_sha256 == authorization.review_diff_sha256
                && review.actor == GateActor::IndependentReviewer
                && review.decision == GateDecision::ChangesRequested
                && self
                    .review_history
                    .last()
                    .is_some_and(|last| last.receipt_uid == authorization.review_receipt_uid)
                && self.implementation_sha256.as_deref()
                    == Some(authorization.review_diff_sha256.as_str())
                && self.reviewed_code_subject_sha256.as_deref()
                    == Some(authorization.review_subject_sha256.as_str())
                && self.reviewed_code_head_sha.as_deref()
                    == Some(authorization.reviewed_head_sha.as_str())
        });
        prior.len() <= MAX_REVIEW_ATTEMPTS
            && attempts >= base_attempts
            && attempts <= base_attempts + authorization.consumed as usize
            && (authorization.consumed && attempts > base_attempts || review_binding_matches)
            && !prior.iter().any(|binding| {
                !is_uuid(&binding.review_receipt_uid)
                    || !is_sha256(&binding.review_subject_sha256)
                    || !is_sha256(&binding.review_diff_sha256)
                    || !crate::core::lifecycle::types::is_git_oid(&binding.reviewed_head_sha)
                    || binding.review_receipt_uid == authorization.review_receipt_uid
                    || binding.review_subject_sha256 == authorization.review_subject_sha256
                    || binding.review_diff_sha256 == authorization.review_diff_sha256
                    || binding.reviewed_head_sha == authorization.reviewed_head_sha
                    || !self.review_history.iter().any(|review| {
                        review.receipt_uid == binding.review_receipt_uid
                            && review.subject_sha256 == binding.review_diff_sha256
                            && review.actor == GateActor::IndependentReviewer
                            && review.decision == GateDecision::ChangesRequested
                    })
            })
            && !prior.iter().enumerate().any(|(index, binding)| {
                prior[..index].iter().any(|other| {
                    other.review_receipt_uid == binding.review_receipt_uid
                        || other.review_subject_sha256 == binding.review_subject_sha256
                        || other.review_diff_sha256 == binding.review_diff_sha256
                        || other.reviewed_head_sha == binding.reviewed_head_sha
                })
            })
    }
}
