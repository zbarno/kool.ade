use crate::core::lifecycle::{GateActor, GateDecision, GateReceipt, TaskRecord};

impl TaskRecord {
    pub(super) fn revise_qa_request(
        &mut self,
        request: crate::runtime_qa::QaRunRequestV1,
        previous_proposal_sha256: String,
        feedback: String,
        expected_revision: u64,
    ) -> Result<(), String> {
        use crate::core::lifecycle::{QaExecutionStatusV1, types::is_sha256};
        let qa = self.qa_execution.as_mut().ok_or("missing QA state")?;
        let old = qa.request.as_ref().ok_or("missing QA request")?;
        let incomplete_report_revision = qa.has_blocked_incomplete_report();
        if !is_sha256(&previous_proposal_sha256)
            || feedback.trim().is_empty()
            || feedback.len() > 4096
            || feedback.contains('\0')
            || !((qa.status == QaExecutionStatusV1::Pending && qa.dispatch_task_revision.is_none())
                || qa.has_blocked_infrastructure_report()
                || qa.has_dispatched_block_without_report()
                || incomplete_report_revision)
            || request.target_id.is_none()
            || request.qa_run_id == request.execution_session_id
            || request.qa_run_id == old.qa_run_id
            || request.qa_run_id == old.execution_session_id
            || request.execution_session_id == old.qa_run_id
            || request.execution_session_id == old.execution_session_id
        {
            return Err("scenario revision requires an undispatched proposal or a recorded infrastructure failure and bounded feedback".into());
        }
        if incomplete_report_revision
            && (old.mode != crate::runtime_qa::QaRunMode::Production
                || old.relevant_platforms != [crate::runtime_qa::QaPlatform::LinuxDesktop]
                || old.workflow_subject.is_some())
        {
            return Err("incomplete report scenario revision is limited to production Linux Desktop requests".into());
        }
        if incomplete_report_revision
            && qa
                .dispatch_task_revision
                .and_then(|revision| revision.checked_add(2))
                != Some(expected_revision)
        {
            return Err(
                "Incomplete report scenario revision is stale for the current task revision".into(),
            );
        }
        let mut comparable = request.clone();
        comparable.qa_run_id.clone_from(&old.qa_run_id);
        comparable
            .execution_session_id
            .clone_from(&old.execution_session_id);
        if &comparable != old {
            return Err("reviewed QA inputs changed before scenario revision".into());
        }
        if qa.has_blocked_infrastructure_report()
            || qa.has_dispatched_block_without_report()
            || incomplete_report_revision
        {
            *qa = crate::core::lifecycle::QaExecutionStateV1::pending();
        }
        qa.request = Some(request);
        qa.request_task_revision = Some(expected_revision);
        qa.scenario_feedback = Some(feedback);
        qa.scenario_observations = None;
        Ok(())
    }

    pub(super) fn valid_qa_request(&self, request: &crate::runtime_qa::QaRunRequestV1) -> bool {
        let correction_is_fresh = self
            .qa_correction_authorization
            .as_ref()
            .is_none_or(|prior| {
                request.qa_run_id != prior.qa_run_id
                    && request.complete_diff_hash != prior.reviewed_diff_sha256
                    && request.code_head_sha != prior.reviewed_head_sha
                    && request.review_subject_sha256 != prior.review_subject_sha256
            });
        correction_is_fresh
            && request.validate().is_ok()
            && request.parent_task_uid == self.task_uid
            && request.feature_uid == self.feature_uid
            && Some(request.code_head_sha.as_str()) == self.reviewed_code_head_sha.as_deref()
            && Some(request.complete_diff_hash.as_str()) == self.implementation_sha256.as_deref()
            && Some(request.review_subject_sha256.as_str())
                == self.reviewed_code_subject_sha256.as_deref()
            && request.approved_spec_hash == self.approved_plan_sha256
            && self.code_review.as_ref().is_some_and(|review| {
                review.decision == GateDecision::Approved
                    && review.subject_sha256 == request.complete_diff_hash
                    && review.author_run_id.as_deref() == Some(request.author_run_id.as_str())
                    && review.author_session_id.as_deref()
                        == Some(request.author_session_id.as_str())
            })
    }

    pub(super) fn valid_qa(&self, receipt: &GateReceipt) -> bool {
        self.implementation_sha256.as_deref() == Some(receipt.subject_sha256.as_str())
            && receipt.subject_uid == self.task_uid
            && receipt.actor == GateActor::IndependentReviewer
            && matches!(
                receipt.prompt_role(),
                Some(
                    crate::harness::prompt_catalog::PromptRole::RuntimeQaReviewer
                        | crate::harness::prompt_catalog::PromptRole::RuntimeQaReviewerV2
                        | crate::harness::prompt_catalog::PromptRole::RuntimeQaReviewerV3
                )
            )
            && receipt.validate().is_ok()
    }
}
