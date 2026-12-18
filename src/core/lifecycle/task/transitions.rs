mod publication;
mod qa;
mod spec;

use super::{
    GateReceipt, MAX_REPAIR_ATTEMPTS, MAX_REVIEW_ATTEMPTS, QaExecutionStateV1, QaExecutionStatusV1,
    TaskEvent, TaskPhase, TaskRecord,
};
use crate::core::lifecycle::types::{GateActor, GateDecision, is_sha256, is_uuid};

impl TaskRecord {
    fn record_review(
        &mut self,
        receipt: GateReceipt,
        reviewed_head_sha: String,
        review_subject_sha256: String,
    ) -> Result<(), String> {
        if self.review_history.len() >= self.max_review_history()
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
        if matches!(&event, TaskEvent::FailedChecklistRemediationProposed { .. }) {
            return Err(
                "failed-checklist adoption requires its dedicated lifecycle transaction".into(),
            );
        }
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
                if self
                    .review_history
                    .iter()
                    .any(|review| review.subject_sha256 == code_sha256)
                {
                    return Err(
                        "implementation must differ from every historically reviewed diff".into(),
                    );
                }
                if let Some(authorization) = self.qa_correction_authorization.as_ref()
                    && authorization.reviewed_diff_sha256 == code_sha256
                {
                    return Err("QA correction must change the reviewed implementation".into());
                }
                self.implementation_sha256 = Some(code_sha256);
                self.reviewed_code_head_sha = None;
                self.reviewed_code_subject_sha256 = None;
                self.code_review = None;
                self.qa_execution = None;
                self.runtime_qa = None;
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
                    && self.review_history.len() < self.max_review_history()
                    && self.can_authorize_consolidated_repair(&authorization) =>
            {
                self.consolidated_repair = Some(authorization.clone());
            }
            TaskEvent::CorrectivePlanAdopted {
                authorization,
                plan,
            } if self.can_adopt_corrective_plan(&authorization, &plan) => {
                self.consolidated_repair = Some(*authorization);
                self.corrective_plan = Some(*plan);
            }
            TaskEvent::ConsolidatedRepairDispatchClaimed {
                review_subject_sha256,
                reviewed_head_sha,
                blocking_finding_ids,
            } if self.phase == TaskPhase::Repairing
                && self.repair_attempts >= MAX_REPAIR_ATTEMPTS
                && self
                    .consolidated_repair
                    .as_ref()
                    .is_some_and(|authorization| {
                        !authorization.consumed
                            && (authorization.corrective_plan.is_none()
                                || self.corrective_dispatch_is_valid())
                            && self.corrective_plan.as_ref().is_none_or(|plan| {
                                same_unique_ids(&blocking_finding_ids, &plan.blocking_finding_ids)
                            })
                            && authorization.review_subject_sha256.as_str() == review_subject_sha256
                            && authorization.reviewed_head_sha.as_str() == reviewed_head_sha
                            && !blocking_finding_ids.is_empty()
                            && blocking_finding_ids.len() <= 128
                            && blocking_finding_ids.iter().all(|id| !id.trim().is_empty())
                            && blocking_finding_ids
                                .iter()
                                .enumerate()
                                .all(|(i, id)| !blocking_finding_ids[..i].contains(id))
                            && same_unique_ids(
                                &blocking_finding_ids,
                                &authorization.blocking_finding_ids,
                            )
                    }) =>
            {
                self.consolidated_repair.as_mut().expect("guarded").consumed = true;
            }
            TaskEvent::BeginConsolidatedRepair if self.can_begin_consolidated_repair() => {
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
            TaskEvent::AuthorizeQaCorrection { authorization }
                if self.valid_qa_correction_authorization(&authorization) =>
            {
                self.qa_correction_authorization = Some(authorization);
                // The old approval remains in append-only review history and
                // its report digests remain in the authorization. The active QA
                // attempt is cleared so it cannot be mistaken for fresh evidence.
                self.code_review = None;
                self.phase = TaskPhase::Running;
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
        let correction_review = self
            .qa_correction_authorization
            .as_ref()
            .is_some_and(|prior| {
                let prior_receipt = self
                    .review_history
                    .iter()
                    .find(|item| item.receipt_uid == prior.review_receipt_uid);
                self.review_history.len() == MAX_REVIEW_ATTEMPTS
                    && receipt.subject_sha256 != prior.reviewed_diff_sha256
                    && reviewed_head_sha != prior.reviewed_head_sha
                    && review_subject_sha256 != prior.review_subject_sha256
                    && prior_receipt.is_some_and(|prior_receipt| {
                        receipt.reviewer_run_id != prior_receipt.reviewer_run_id
                            && receipt.reviewer_session_id != prior_receipt.reviewer_session_id
                    })
            });
        let corrective_plan_present = self.corrective_plan.is_some();
        let corrective_review = corrective_plan_present
            && self.corrective_review_is_fresh(receipt, reviewed_head_sha, review_subject_sha256);
        let post_correction_repair_review = !corrective_plan_present
            && self.qa_correction_authorization.is_some()
            && self.review_history.len() > MAX_REVIEW_ATTEMPTS
            && self.repair_attempts as usize >= MAX_REVIEW_ATTEMPTS
            && self
                .consolidated_repair
                .as_ref()
                .is_some_and(|authorization| {
                    let prior = self
                        .review_history
                        .iter()
                        .find(|review| review.receipt_uid == authorization.review_receipt_uid);
                    authorization.consumed
                        && !self.review_history[MAX_REVIEW_ATTEMPTS - 1..]
                            .iter()
                            .any(|prior| {
                                receipt.reviewer_run_id.as_deref().is_some_and(|run_id| {
                                    prior.reviewer_run_id.as_deref() == Some(run_id)
                                }) || receipt.reviewer_session_id.as_deref().is_some_and(
                                    |session_id| {
                                        prior.reviewer_session_id.as_deref() == Some(session_id)
                                    },
                                )
                            })
                        && self.review_history.last().is_some_and(|prior| {
                            prior.decision == GateDecision::ChangesRequested
                                && prior.receipt_uid == authorization.review_receipt_uid
                        })
                        && prior.is_some_and(|prior| {
                            receipt.reviewer_run_id.as_deref() != prior.reviewer_run_id.as_deref()
                                && receipt.reviewer_session_id.as_deref()
                                    != prior.reviewer_session_id.as_deref()
                        })
                        && receipt.subject_sha256 != authorization.review_diff_sha256
                        && reviewed_head_sha != authorization.reviewed_head_sha
                        && review_subject_sha256 != authorization.review_subject_sha256
                        && self.qa_correction_authorization.as_ref().is_some_and(|qa| {
                            receipt.subject_sha256 != qa.reviewed_diff_sha256
                                && reviewed_head_sha != qa.reviewed_head_sha
                                && review_subject_sha256 != qa.review_subject_sha256
                        })
                        && authorization.prior_review_bindings.iter().all(|binding| {
                            receipt.subject_sha256 != binding.review_diff_sha256
                                && reviewed_head_sha != binding.reviewed_head_sha
                                && review_subject_sha256 != binding.review_subject_sha256
                        })
                });
        let history_gate = if corrective_plan_present {
            corrective_review
        } else {
            self.review_history.len() < MAX_REVIEW_ATTEMPTS
                || correction_review
                || post_correction_repair_review
        };
        self.implementation_sha256.as_deref() == Some(receipt.subject_sha256.as_str())
            && history_gate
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

fn same_unique_ids(left: &[String], right: &[String]) -> bool {
    left.len() == right.len()
        && right
            .iter()
            .enumerate()
            .all(|(index, id)| !right[..index].contains(id))
        && left.iter().all(|id| right.contains(id))
}
