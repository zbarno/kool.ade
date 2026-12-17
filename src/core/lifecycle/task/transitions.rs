mod publication;
mod qa;
mod spec;

use super::{
    GateReceipt, MAX_REPAIR_ATTEMPTS, MAX_REVIEW_ATTEMPTS, QaExecutionStateV1, QaExecutionStatusV1,
    TaskEvent, TaskPhase, TaskRecord,
};
use crate::core::lifecycle::types::{GateActor, GateDecision, is_sha256, is_uuid};

impl TaskRecord {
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
    }

    fn record_review(
        &mut self,
        receipt: GateReceipt,
        reviewed_head_sha: String,
        review_subject_sha256: String,
    ) -> Result<(), String> {
        if self.review_history.len() == MAX_REVIEW_ATTEMPTS
            || self
                .review_history
                .iter()
                .any(|prior| prior.receipt_uid == receipt.receipt_uid)
        {
            return Err("review history is exhausted or receipt was replayed".into());
        }
        self.review_history.push(receipt.clone());
        self.reviewed_code_head_sha = Some(reviewed_head_sha);
        self.reviewed_code_subject_sha256 = Some(review_subject_sha256);
        match receipt.decision {
            GateDecision::Approved => {
                self.code_review = Some(receipt);
                self.qa_execution = Some(QaExecutionStateV1::pending());
                self.phase = TaskPhase::AwaitingRuntimeQa;
            }
            GateDecision::Rejected | GateDecision::ChangesRequested => {
                self.code_review = Some(receipt);
                self.phase = TaskPhase::Repairing;
            }
            GateDecision::NotApplicable => unreachable!(),
        }
        self.runtime_qa = None;
        self.spec_reconciliation = None;
        Ok(())
    }

    pub fn apply(&mut self, expected_revision: u64, event: TaskEvent) -> Result<(), String> {
        self.validate()?;
        if self.revision != expected_revision {
            return Err("task revision is stale".into());
        }
        if self.revision == u64::MAX {
            return Err("task revision is exhausted".into());
        }
        if publication::apply(self, &event) {
            self.revision += 1;
            return self.validate();
        }
        match event {
            TaskEvent::Start if self.phase == TaskPhase::Ready => {
                self.phase = TaskPhase::Running;
            }
            TaskEvent::ImplementationFinished { code_sha256 }
                if self.phase == TaskPhase::Running && is_sha256(&code_sha256) =>
            {
                self.implementation_sha256 = Some(code_sha256);
                self.reviewed_code_head_sha = None;
                self.reviewed_code_subject_sha256 = None;
                self.code_review = None;
                self.runtime_qa = None;
                self.qa_execution = None;
                self.spec_reconciliation = None;
                self.pr_work_item_uid = None;
                self.phase = if self.repair_attempts > 0 {
                    TaskPhase::ReReview
                } else {
                    TaskPhase::AwaitingReview
                };
            }
            TaskEvent::CodeReview {
                receipt,
                reviewed_head_sha,
                review_subject_sha256,
            } if matches!(
                self.phase,
                TaskPhase::AwaitingReview | TaskPhase::ReReview | TaskPhase::AwaitingRuntimeQa
            ) && !self
                .qa_execution
                .as_ref()
                .is_some_and(|qa| qa.status == QaExecutionStatusV1::Running)
                && self.valid_review(&receipt, &reviewed_head_sha, &review_subject_sha256) =>
            {
                self.record_review(receipt, reviewed_head_sha, review_subject_sha256)?;
            }
            TaskEvent::ReviewEvidenceRetry {
                receipt,
                reviewed_head_sha,
                review_subject_sha256,
                prior_receipt_sha256,
                prior_lifecycle_receipt_uid,
                prior_review_subject_sha256,
                prior_reviewer_run_id,
                prior_reviewer_session_id,
                prior_outcome,
                prior_findings_count,
                verification_sha256,
            } if self.phase == TaskPhase::Repairing
                && prior_outcome
                    == crate::harness::prompt_catalog::ReviewOutcomeV1::ReviewUnable
                && prior_findings_count == 0
                && is_sha256(&prior_receipt_sha256)
                && is_sha256(&verification_sha256)
                && self.reviewed_code_subject_sha256.as_deref()
                    == Some(prior_review_subject_sha256.as_str())
                && self.reviewed_code_head_sha.as_deref() == Some(reviewed_head_sha.as_str())
                && self.code_review.as_ref().is_some_and(|prior| {
                    prior.decision == GateDecision::ChangesRequested
                        && prior.receipt_uid == prior_lifecycle_receipt_uid
                        && prior.reviewer_run_id.as_deref() == Some(prior_reviewer_run_id.as_str())
                        && prior.reviewer_session_id.as_deref()
                            == Some(prior_reviewer_session_id.as_str())
                        && prior.author_run_id == receipt.author_run_id
                        && prior.author_session_id == receipt.author_session_id
                        && prior.subject_sha256
                            == self.implementation_sha256.clone().unwrap_or_default()
                })
                && review_subject_sha256 != prior_review_subject_sha256
                && receipt.reviewer_run_id.as_deref() != Some(prior_reviewer_run_id.as_str())
                && receipt.reviewer_session_id.as_deref()
                    != Some(prior_reviewer_session_id.as_str())
                && receipt.evidence_refs.iter().any(|reference| {
                    reference == &format!("verification-sha256:{verification_sha256}")
                })
                && receipt
                    .evidence_refs
                    .iter()
                    .any(|reference| reference == "application-verification-results-v1")
                && !self
                    .qa_execution
                    .as_ref()
                    .is_some_and(|qa| qa.status == QaExecutionStatusV1::Running)
                && self.valid_review(&receipt, &reviewed_head_sha, &review_subject_sha256) =>
            {
                self.record_review(receipt, reviewed_head_sha, review_subject_sha256)?;
            }
            TaskEvent::BeginRepair
                if self.phase == TaskPhase::Repairing
                    && self.repair_attempts < MAX_REPAIR_ATTEMPTS =>
            {
                self.repair_attempts += 1;
                self.phase = TaskPhase::Running;
                self.code_review = None;
                self.reviewed_code_head_sha = None;
                self.reviewed_code_subject_sha256 = None;
                self.runtime_qa = None;
                self.qa_execution = None;
                self.spec_reconciliation = None;
            }
            TaskEvent::ConsolidatedRepairAuthorized { authorization }
                if self.phase == TaskPhase::Repairing
                    && self.repair_attempts == MAX_REPAIR_ATTEMPTS
                    && self.consolidated_repair.is_none()
                    && self.valid_consolidated_repair_authorization(&authorization) =>
            {
                self.consolidated_repair = Some(authorization.clone());
            }
            TaskEvent::ConsolidatedRepairDispatchClaimed {
                review_subject_sha256,
                reviewed_head_sha,
                blocking_finding_ids,
            } if self.phase == TaskPhase::Repairing
                && self.repair_attempts == MAX_REPAIR_ATTEMPTS
                && self
                    .consolidated_repair
                    .as_ref()
                    .is_some_and(|authorization| {
                        !authorization.consumed
                            && authorization.review_subject_sha256.as_str() == review_subject_sha256
                            && authorization.reviewed_head_sha.as_str() == reviewed_head_sha
                            && !blocking_finding_ids.is_empty()
                            && blocking_finding_ids.len() <= 128
                            && blocking_finding_ids.iter().all(|id| !id.trim().is_empty())
                            && blocking_finding_ids
                                .iter()
                                .enumerate()
                                .all(|(i, id)| !blocking_finding_ids[..i].contains(id))
                            && blocking_finding_ids
                                .iter()
                                .all(|id| authorization.blocking_finding_ids.contains(id))
                    }) =>
            {
                self.consolidated_repair.as_mut().expect("guarded").consumed = true;
            }
            TaskEvent::BeginConsolidatedRepair
                if self.phase == TaskPhase::Repairing
                    && self.repair_attempts == MAX_REPAIR_ATTEMPTS
                    && self
                        .consolidated_repair
                        .as_ref()
                        .is_some_and(|authorization| {
                            authorization.consumed
                                && authorization.task_uid == self.task_uid
                                && authorization.approved_plan_sha256 == self.approved_plan_sha256
                                && self.reviewed_code_subject_sha256.as_deref()
                                    == Some(authorization.review_subject_sha256.as_str())
                                && self.reviewed_code_head_sha.as_deref()
                                    == Some(authorization.reviewed_head_sha.as_str())
                                && self.code_review.as_ref().is_some_and(|receipt| {
                                    receipt.receipt_uid == authorization.review_receipt_uid
                                        && receipt.decision == GateDecision::ChangesRequested
                                        && receipt.actor == GateActor::IndependentReviewer
                                })
                        }) =>
            {
                self.repair_attempts += 1;
                self.consolidated_repair.as_mut().expect("guarded").consumed = true;
                self.phase = TaskPhase::Running;
                self.code_review = None;
                self.reviewed_code_head_sha = None;
                self.reviewed_code_subject_sha256 = None;
                self.runtime_qa = None;
                self.qa_execution = None;
                self.spec_reconciliation = None;
            }
            TaskEvent::RuntimeQaRequested(request)
                if self.phase == TaskPhase::AwaitingRuntimeQa
                    && self.valid_qa_request(&request) =>
            {
                let qa = self
                    .qa_execution
                    .get_or_insert_with(QaExecutionStateV1::pending);
                if matches!(
                    qa.status,
                    QaExecutionStatusV1::Completed | QaExecutionStatusV1::Running
                ) {
                    return Err("completed or running runtime QA cannot be replaced".into());
                }
                qa.scenario_feedback = None;
                qa.scenario_observations = None;
                qa.request = Some(request);
                qa.applicability = None;
                qa.status = QaExecutionStatusV1::Pending;
                qa.blocked_reason = None;
                qa.result_sha256 = None;
                qa.evidence_manifest_sha256 = None;
                qa.reviewer_execution_id = None;
                qa.reviewer_session_id = None;
                qa.applicability = None;
                qa.request_task_revision = Some(expected_revision);
                qa.dispatch_task_revision = None;
            }
            TaskEvent::RuntimeQaScenarioRevisionRequested {
                request,
                previous_proposal_sha256,
                feedback,
            } if self.phase == TaskPhase::AwaitingRuntimeQa && self.valid_qa_request(&request) => {
                self.revise_qa_request(
                    *request,
                    previous_proposal_sha256,
                    feedback,
                    expected_revision,
                )?;
            }
            TaskEvent::RuntimeQaScenarioObservationsProvided {
                request_id,
                observations,
            } if self.phase == TaskPhase::AwaitingRuntimeQa => {
                let qa = self
                    .qa_execution
                    .as_mut()
                    .ok_or("runtime QA state is missing")?;
                let request = qa.request.as_ref().ok_or("runtime QA request is missing")?;
                let note = observations.trim();
                if qa.status != QaExecutionStatusV1::Pending
                    || qa.dispatch_task_revision.is_some()
                    || request.workflow_subject.is_some()
                    || request.qa_run_id != request_id
                    || note.len() > 4096
                    || note.contains('\0')
                {
                    return Err("scenario observations require a pending non-workflow request and at most 4096 bytes".into());
                }
                qa.scenario_observations = if note.is_empty() {
                    None
                } else {
                    Some(super::BoundScenarioObservationsV1 {
                        task_revision: expected_revision,
                        request_id,
                        text: note.to_owned(),
                    })
                };
            }
            TaskEvent::RuntimeQaWorkerStarted { request_id }
                if self.phase == TaskPhase::AwaitingRuntimeQa =>
            {
                self.qa_execution
                    .as_mut()
                    .ok_or("runtime QA state is missing")?
                    .record_worker_started(&request_id, expected_revision)?;
            }
            TaskEvent::RuntimeQaBlocked {
                request_id,
                reason,
                result_sha256,
                evidence_manifest_sha256,
            } if self.phase == TaskPhase::AwaitingRuntimeQa => {
                self.qa_execution
                    .as_mut()
                    .ok_or("runtime QA state is missing")?
                    .record_block(&request_id, reason, result_sha256, evidence_manifest_sha256)?;
            }
            TaskEvent::RuntimeQaUnavailable { reason }
                if self.phase == TaskPhase::AwaitingRuntimeQa =>
            {
                self.qa_execution
                    .as_mut()
                    .ok_or("runtime QA state is missing")?
                    .record_unavailable(reason)?;
            }
            TaskEvent::RuntimeQaCompleted {
                receipt,
                request_id,
                result_sha256,
                evidence_manifest_sha256,
                reviewer_execution_id,
                reviewer_session_id,
            } if self.phase == TaskPhase::AwaitingRuntimeQa && self.valid_qa(&receipt) => {
                self.qa_execution
                    .as_mut()
                    .ok_or("runtime QA state is missing")?
                    .record_completion(
                        &self.task_uid,
                        super::qa::QaCompletion {
                            qa_run_id: request_id,
                            result_sha256,
                            evidence_manifest_sha256,
                            reviewer_execution_id,
                            reviewer_session_id,
                        },
                        &receipt,
                    )?;
                match receipt.decision {
                    GateDecision::Approved => {
                        self.runtime_qa = Some(receipt);
                        self.phase = TaskPhase::AwaitingSpecReconciliation;
                    }
                    GateDecision::Rejected | GateDecision::ChangesRequested => {
                        self.runtime_qa = Some(receipt);
                        self.phase = TaskPhase::Repairing;
                    }
                    GateDecision::NotApplicable => {
                        return Err("independent runtime QA cannot be marked not applicable".into());
                    }
                }
                self.spec_reconciliation = None;
            }
            TaskEvent::RuntimeQaNotApplicable {
                assessment,
                reviewer_receipt,
                receipt,
            } if self.phase == TaskPhase::AwaitingRuntimeQa
                && super::qa::valid_not_applicable(
                    self,
                    &assessment,
                    &reviewer_receipt,
                    &receipt,
                ) =>
            {
                self.qa_execution
                    .as_mut()
                    .ok_or("runtime QA state is missing")?
                    .record_not_applicable(*assessment)?;
                self.runtime_qa = Some(*receipt);
                self.phase = TaskPhase::AwaitingSpecReconciliation;
                self.spec_reconciliation = None;
            }
            TaskEvent::ReconcileSpec {
                receipt,
                pr_work_item_uid,
            } if self.phase == TaskPhase::AwaitingSpecReconciliation
                && self.parent_task_uid.is_none()
                && self.valid_spec_receipt(&receipt)
                && is_uuid(&pr_work_item_uid) =>
            {
                self.spec_reconciliation = Some(receipt);
                self.spec_reconciliation_blocker = None;
                self.spec_reconciliation_proposal_sha256 = None;
                self.spec_reconciliation_spec_sha256 = None;
                self.spec_reconciliation_proposal_json = None;
                self.pr_work_item_uid = Some(pr_work_item_uid);
                self.phase = TaskPhase::Done;
            }
            TaskEvent::SpecReconciliationBlocked {
                reason,
                proposal_sha256,
                spec_sha256,
                proposal_json,
            } if self.phase == TaskPhase::AwaitingSpecReconciliation
                && self.valid_spec_blocker(&reason, &proposal_sha256, &spec_sha256) =>
            {
                self.spec_reconciliation_blocker = Some(reason);
                self.spec_reconciliation_proposal_sha256 = Some(proposal_sha256);
                self.spec_reconciliation_spec_sha256 = Some(spec_sha256);
                self.spec_reconciliation_proposal_json = proposal_json;
            }
            TaskEvent::SpecReconciliationRetry {
                current_spec_sha256,
            } if self.phase == TaskPhase::AwaitingSpecReconciliation
                && is_sha256(&current_spec_sha256)
                && self.spec_reconciliation_blocker.is_some()
                && self.spec_reconciliation_spec_sha256.as_deref()
                    != Some(current_spec_sha256.as_str()) =>
            {
                self.spec_reconciliation_blocker = None;
                self.spec_reconciliation_proposal_sha256 = None;
                self.spec_reconciliation_spec_sha256 = None;
                self.spec_reconciliation_proposal_json = None;
            }
            TaskEvent::SpecReconciliationSizePreflightRetry {
                current_spec_sha256,
                blocker_sha256,
            } if self.valid_size_preflight_retry(&current_spec_sha256, &blocker_sha256) => {
                self.spec_reconciliation_blocker = None;
                self.spec_reconciliation_proposal_sha256 = None;
                self.spec_reconciliation_spec_sha256 = None;
                self.spec_reconciliation_proposal_json = None;
            }
            TaskEvent::SpecReconciliationCorrectionRequested {
                current_spec_sha256,
                proposal_sha256,
            } if self.valid_corrected_proposal_retry(&current_spec_sha256, &proposal_sha256) => {
                self.spec_reconciliation_blocker = None;
                self.spec_reconciliation_proposal_sha256 = None;
                self.spec_reconciliation_spec_sha256 = None;
                self.spec_reconciliation_proposal_json = None;
            }
            TaskEvent::SubtaskReconciled { receipt }
                if self.phase == TaskPhase::AwaitingSpecReconciliation
                    && self.parent_task_uid.is_some()
                    && self.valid_spec_receipt(&receipt) =>
            {
                self.spec_reconciliation = Some(receipt);
                self.pr_work_item_uid = None;
                self.phase = TaskPhase::Done;
            }
            TaskEvent::Cancel
                if !matches!(
                    self.phase,
                    TaskPhase::Done
                        | TaskPhase::PrPending
                        | TaskPhase::PrOpened
                        | TaskPhase::PrMerged
                        | TaskPhase::Failed
                        | TaskPhase::Cancelled
                ) && !self
                    .qa_execution
                    .as_ref()
                    .is_some_and(|qa| qa.status == QaExecutionStatusV1::Running) =>
            {
                self.phase = TaskPhase::Cancelled;
            }
            _ => return Err("task lifecycle transition is not allowed".into()),
        }
        self.revision += 1;
        self.validate()
    }

    fn valid_review(
        &self,
        receipt: &GateReceipt,
        reviewed_head_sha: &str,
        review_subject_sha256: &str,
    ) -> bool {
        self.implementation_sha256.as_deref() == Some(receipt.subject_sha256.as_str())
            && super::super::types::is_git_oid(reviewed_head_sha)
            && is_sha256(review_subject_sha256)
            && receipt.subject_uid == self.task_uid
            && receipt.actor == GateActor::IndependentReviewer
            && receipt.prompt_role().is_some_and(|role| {
                matches!(
                    role,
                    crate::harness::prompt_catalog::PromptRole::CodeReviewer
                        | crate::harness::prompt_catalog::PromptRole::CodeReviewerV3
                        | crate::harness::prompt_catalog::PromptRole::CodeReviewerV2
                        | crate::harness::prompt_catalog::PromptRole::CodeReviewerV1
                )
            })
            && receipt.validate().is_ok()
    }
}
