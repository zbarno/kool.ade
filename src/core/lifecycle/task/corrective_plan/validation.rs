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
            && self.failed_checklist_is_anchored(plan)
            && self.consolidated_repair.as_ref().is_some_and(|grant| {
                self.review_history
                    .iter()
                    .find(|receipt| receipt.receipt_uid == plan.rejected_receipt_uid)
                    .is_some_and(|receipt| {
                        grant.direction_created_at_unix_ms > receipt.recorded_at_unix_ms
                    })
                    && grant.corrective_plan.as_ref().is_some_and(|anchor| {
                        anchor.well_formed()
                            && anchor.task_spec_sha256 == plan.task_spec_sha256
                            && anchor.review_history_revision == grant.authorized_at_revision
                            && anchor.prior_grant_decision_uid != grant.direction_decision_uid
                            && anchor.prior_grant_decision_uid
                                == plan.prior_grant.direction_decision_uid
                            && super::digest(&plan.prior_grant).as_deref()
                                == Some(anchor.prior_grant_sha256.as_str())
                            && plan.prior_grant.consumed
                            && plan.prior_grant.task_uid == self.task_uid
                            && plan.prior_grant.approved_plan_sha256 == self.approved_plan_sha256
                            && Self::preserves_prior_grant_chain(plan)
                            && self.corrective_plan_provenance_is_valid(plan)
                            && super::plan_items_sha256(
                                &plan.items,
                                plan.failed_checklist.as_deref(),
                            )
                            .as_deref()
                                == Some(anchor.plan_items_sha256.as_str())
                            && {
                                let prefix_len =
                                    if self.review_history.last().is_some_and(|review| {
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

    fn failed_checklist_is_anchored(&self, plan: &super::CorrectivePlanV1) -> bool {
        let Some(failed) = plan.failed_checklist.as_ref() else {
            return true;
        };
        let Some((index, receipt)) = self
            .review_history
            .iter()
            .enumerate()
            .find(|(_, receipt)| receipt.receipt_uid == failed.rejected_receipt_uid)
        else {
            return false;
        };
        let evidence_digest = format!("review-receipt-sha256:{}", failed.review_receipt_sha256);
        let nested_anchor_is_valid =
            failed
                .prior_plan
                .failed_checklist
                .as_ref()
                .is_none_or(|prior| {
                    prior.prior_plan.failed_checklist.is_none()
                        && Self::failed_checklist_matches_plan(&failed.prior_plan, prior)
                        && self.failed_receipt_is_anchored(prior, Some(index.saturating_sub(1)))
                });
        nested_anchor_is_valid
            && Self::failed_checklist_matches_plan(plan, failed)
            && receipt.actor == crate::core::lifecycle::GateActor::IndependentReviewer
            && receipt.decision == crate::core::lifecycle::GateDecision::ChangesRequested
            && receipt.subject_uid == self.task_uid
            && receipt.subject_sha256 == failed.rejected_diff_sha256
            && receipt.validate().is_ok()
            && receipt
                .prompt_role()
                .is_some_and(super::eligibility::is_code_reviewer)
            && receipt
                .evidence_refs
                .iter()
                .any(|reference| reference == "review-checklist-evidence:v1")
            && receipt
                .evidence_refs
                .iter()
                .any(|reference| reference == "checklist-test-bindings-v1")
            && receipt
                .evidence_refs
                .iter()
                .any(|reference| reference == &evidence_digest)
            && index + 1 >= self.review_history.len().saturating_sub(1)
    }

    #[cfg(test)]
    pub(in crate::core::lifecycle) fn failed_checklist_is_anchored_for_test(
        &self,
        plan: &super::CorrectivePlanV1,
    ) -> bool {
        self.failed_checklist_is_anchored(plan)
    }

    fn failed_receipt_is_anchored(
        &self,
        failed: &super::FailedChecklistRemediationV1,
        expected_index: Option<usize>,
    ) -> bool {
        let Some((index, receipt)) = self
            .review_history
            .iter()
            .enumerate()
            .find(|(_, receipt)| receipt.receipt_uid == failed.rejected_receipt_uid)
        else {
            return false;
        };
        let evidence_digest = format!("review-receipt-sha256:{}", failed.review_receipt_sha256);
        expected_index.is_none_or(|expected| index == expected)
            && failed.prior_plan.failed_checklist.is_none()
            && receipt.actor == crate::core::lifecycle::GateActor::IndependentReviewer
            && receipt.decision == crate::core::lifecycle::GateDecision::ChangesRequested
            && receipt.subject_uid == self.task_uid
            && receipt.subject_sha256 == failed.rejected_diff_sha256
            && receipt.validate().is_ok()
            && receipt
                .prompt_role()
                .is_some_and(super::eligibility::is_code_reviewer)
            && receipt
                .evidence_refs
                .iter()
                .any(|reference| reference == "review-checklist-evidence:v1")
            && receipt
                .evidence_refs
                .iter()
                .any(|reference| reference == "checklist-test-bindings-v1")
            && receipt
                .evidence_refs
                .iter()
                .any(|reference| reference == &evidence_digest)
    }

    fn corrective_plan_provenance_is_valid(&self, plan: &super::CorrectivePlanV1) -> bool {
        let Some(failed) = plan.failed_checklist.as_ref() else {
            return plan.prior_grant.consumed
                && plan.prior_grant.task_uid == self.task_uid
                && plan.prior_grant.approved_plan_sha256 == self.approved_plan_sha256
                && plan.prior_grant.corrective_plan.is_none();
        };
        let prior = &failed.prior_plan;
        let prior_within_depth = prior
            .failed_checklist
            .as_ref()
            .is_none_or(|failed| failed.prior_plan.failed_checklist.is_none());
        if !prior_within_depth {
            return false;
        }
        let prior_provenance_is_valid = self.corrective_plan_provenance_is_valid(prior);
        let Some(anchor) = plan.prior_grant.corrective_plan.as_ref() else {
            return false;
        };
        let Some(receipt_index) = self
            .review_history
            .iter()
            .position(|receipt| receipt.receipt_uid == prior.rejected_receipt_uid)
        else {
            return false;
        };
        anchor.well_formed()
            && prior
                .failed_checklist
                .as_ref()
                .is_none_or(|failed| Self::failed_checklist_matches_plan(prior, failed))
            && prior_provenance_is_valid
            && plan.prior_grant.consumed
            && plan.prior_grant.task_uid == self.task_uid
            && plan.prior_grant.approved_plan_sha256 == self.approved_plan_sha256
            && super::failed_checklist::grant_timestamp_is_between_rejections(
                self,
                &prior.prior_grant,
                &prior.rejected_receipt_uid,
            )
            && plan.prior_grant.direction_decision_uid == prior.decision_uid
            && plan.prior_grant.source_message_id == prior.source_message_id
            && plan.prior_grant.source_context_sha256 == prior.source_context_sha256
            && plan.prior_grant.direction_sha256 == prior.direction_sha256
            && plan.prior_grant.review_receipt_uid == prior.rejected_receipt_uid
            && plan.prior_grant.review_diff_sha256 == prior.rejected_diff_sha256
            && plan.prior_grant.reviewed_head_sha == prior.rejected_head_sha
            && plan.prior_grant.review_subject_sha256 == prior.rejected_subject_sha256
            && plan.prior_grant.blocking_finding_ids == prior.blocking_finding_ids
            && plan.prior_grant.prior_review_bindings == prior.prior_review_bindings
            && Self::preserves_prior_grant_chain(prior)
            && anchor.task_spec_sha256 == prior.task_spec_sha256
            && prior.task_spec_sha256 == self.task_spec_sha256.clone().unwrap_or_default()
            && prior.approved_plan_sha256 == self.approved_plan_sha256
            && super::failed_checklist::grant_timestamp_is_between_rejections(
                self,
                &plan.prior_grant,
                &failed.rejected_receipt_uid,
            )
            && anchor.prior_grant_decision_uid == prior.prior_grant.direction_decision_uid
            && super::digest(&prior.prior_grant).as_deref()
                == Some(anchor.prior_grant_sha256.as_str())
            && super::plan_items_sha256(&prior.items, prior.failed_checklist.as_deref()).as_deref()
                == Some(anchor.plan_items_sha256.as_str())
            && super::digest(&self.review_history[..=receipt_index]).as_deref()
                == Some(anchor.review_history_sha256.as_str())
            && anchor.review_history_revision == plan.prior_grant.authorized_at_revision
    }

    fn failed_checklist_matches_plan(
        plan: &super::CorrectivePlanV1,
        failed: &super::FailedChecklistRemediationV1,
    ) -> bool {
        plan.decision_uid == failed.revised_decision_uid
            && plan.rejected_receipt_uid == failed.rejected_receipt_uid
            && plan.rejected_head_sha == failed.rejected_head_sha
            && plan.rejected_diff_sha256 == failed.rejected_diff_sha256
            && plan.rejected_subject_sha256 == failed.rejected_subject_sha256
            && plan.blocking_finding_ids == failed.blocking_finding_ids
            && super::failed_checklist::revised_items_match(failed, &plan.items)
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
