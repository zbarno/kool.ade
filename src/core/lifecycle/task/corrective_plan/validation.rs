impl super::super::TaskRecord {
    pub(in crate::core::lifecycle::task) fn corrective_plan_is_valid(&self) -> bool {
        let Some(plan) = self.corrective_plan.as_ref() else {
            return self
                .consolidated_repair
                .as_ref()
                .is_none_or(|grant| grant.corrective_plan.is_none());
        };
        plan.well_formed()
            && plan.task_spec_sha256 == self.task_spec_sha256.clone().unwrap_or_default()
            && plan.approved_plan_sha256 == self.approved_plan_sha256
            && self.consolidated_repair.as_ref().is_some_and(|grant| {
                grant.corrective_plan.as_ref().is_some_and(|anchor| {
                    anchor.well_formed()
                        && anchor.task_spec_sha256 == plan.task_spec_sha256
                        && anchor.review_history_revision == grant.authorized_at_revision
                        && anchor.prior_grant_decision_uid != grant.direction_decision_uid
                        && anchor.prior_grant_decision_uid
                            == plan.prior_grant.direction_decision_uid
                        && super::digest(&plan.prior_grant).as_deref()
                            == Some(anchor.prior_grant_sha256.as_str())
                        && plan.prior_grant.consumed
                        && plan.prior_grant.corrective_plan.is_none()
                        && plan.prior_grant.task_uid == self.task_uid
                        && plan.prior_grant.approved_plan_sha256 == self.approved_plan_sha256
                        && Self::preserves_prior_grant_chain(plan)
                        && super::digest(&plan.items).as_deref()
                            == Some(anchor.plan_items_sha256.as_str())
                        && {
                            let prefix_len = if self.review_history.last().is_some_and(|review| {
                                review.receipt_uid != plan.rejected_receipt_uid
                            }) {
                                self.review_history.len().saturating_sub(1)
                            } else {
                                self.review_history.len()
                            };
                            super::digest(&self.review_history[..prefix_len]).as_deref()
                                == Some(anchor.review_history_sha256.as_str())
                        }
                        && grant.direction_decision_uid == plan.decision_uid
                        && grant.source_message_id == plan.source_message_id
                        && grant.source_context_sha256 == plan.source_context_sha256
                        && grant.direction_sha256 == plan.direction_sha256
                        && grant.approved_plan_sha256 == plan.approved_plan_sha256
                        && grant.blocking_finding_ids == plan.blocking_finding_ids
                        && grant.prior_review_bindings == plan.prior_review_bindings
                        && grant.review_receipt_uid == plan.rejected_receipt_uid
                        && grant.reviewed_head_sha == plan.rejected_head_sha
                        && grant.review_diff_sha256 == plan.rejected_diff_sha256
                        && grant.review_subject_sha256 == plan.rejected_subject_sha256
                        && self.corrective_plan_bindings_are_ordered(plan)
                })
            })
    }

    fn corrective_plan_bindings_are_ordered(&self, plan: &super::CorrectivePlanV1) -> bool {
        let mut previous_index = None;
        for binding in &plan.prior_review_bindings {
            let Some((index, receipt)) = self
                .review_history
                .iter()
                .enumerate()
                .find(|(_, receipt)| receipt.receipt_uid == binding.review_receipt_uid)
            else {
                return false;
            };
            if previous_index.is_some_and(|previous| index <= previous)
                || receipt.subject_sha256 != binding.review_diff_sha256
                || receipt.actor != crate::core::lifecycle::GateActor::IndependentReviewer
                || receipt.decision != crate::core::lifecycle::GateDecision::ChangesRequested
            {
                return false;
            }
            previous_index = Some(index);
        }
        self.review_history
            .iter()
            .enumerate()
            .any(|(index, receipt)| {
                previous_index.is_none_or(|previous| index > previous)
                    && receipt.receipt_uid == plan.rejected_receipt_uid
                    && receipt.subject_sha256 == plan.rejected_diff_sha256
                    && receipt.actor == crate::core::lifecycle::GateActor::IndependentReviewer
                    && receipt.decision == crate::core::lifecycle::GateDecision::ChangesRequested
            })
    }

    fn preserves_prior_grant_chain(plan: &super::CorrectivePlanV1) -> bool {
        let mut expected = plan.prior_grant.prior_review_bindings.clone();
        expected.push(super::super::ConsolidatedRepairReviewBindingV1 {
            review_receipt_uid: plan.prior_grant.review_receipt_uid.clone(),
            review_subject_sha256: plan.prior_grant.review_subject_sha256.clone(),
            review_diff_sha256: plan.prior_grant.review_diff_sha256.clone(),
            reviewed_head_sha: plan.prior_grant.reviewed_head_sha.clone(),
        });
        plan.prior_review_bindings == expected
    }
}
