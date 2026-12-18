use super::*;
use sha2::Digest as _;

#[path = "task/not_applicable.rs"]
mod not_applicable;
#[path = "task/qa_correction.rs"]
pub(crate) mod qa_correction;

#[test]
fn stale_or_same_context_review_cannot_advance_task_to_done() {
    let task_uid = id();
    let feature_uid = id();
    let code_sha = "c".repeat(64);
    let mut task = TaskRecord {
        schema_version: 1,
        task_uid: task_uid.clone(),
        feature_uid,
        planning_item_uid: None,
        task_spec_sha256: None,
        parent_task_uid: Some(id()),
        subtask_uids: Vec::new(),
        dependency_task_uids: Vec::new(),
        approved_requirement_ids: Vec::new(),
        phase: TaskPhase::Ready,
        revision: 0,
        approved_plan_sha256: "b".repeat(64),
        implementation_sha256: None,
        reviewed_code_head_sha: None,
        reviewed_code_subject_sha256: None,
        code_review: None,
        review_history: Vec::new(),
        repair_attempts: 0,
        consolidated_repair: None,
        corrective_plan: None,
        qa_correction_authorization: None,
        runtime_qa: None,
        qa_execution: None,
        spec_reconciliation: None,
        spec_reconciliation_blocker: None,
        spec_reconciliation_proposal_sha256: None,
        spec_reconciliation_spec_sha256: None,
        spec_reconciliation_proposal_json: None,
        pr_work_item_uid: None,
    };
    let mut missing_requirements = serde_json::to_value(&task).unwrap();
    assert!(
        !missing_requirements
            .as_object()
            .unwrap()
            .contains_key("consolidated_repair")
    );
    assert!(
        !missing_requirements
            .as_object()
            .unwrap()
            .contains_key("qa_correction_authorization")
    );
    let mut legacy_record = missing_requirements.clone();
    legacy_record
        .as_object_mut()
        .unwrap()
        .remove("consolidated_repair");
    legacy_record
        .as_object_mut()
        .unwrap()
        .remove("qa_correction_authorization");
    let restored: TaskRecord = serde_json::from_value(legacy_record).unwrap();
    assert!(restored.consolidated_repair.is_none());
    missing_requirements
        .as_object_mut()
        .unwrap()
        .remove("approved_requirement_ids");
    assert!(serde_json::from_value::<TaskRecord>(missing_requirements).is_err());

    task.apply(0, TaskEvent::Start).unwrap();
    task.apply(
        1,
        TaskEvent::ImplementationFinished {
            code_sha256: code_sha.clone(),
        },
    )
    .unwrap();
    let mut review = receipt(
        GateActor::IndependentReviewer,
        GateDecision::Approved,
        &task_uid,
    );
    review.subject_sha256 = "d".repeat(64);
    assert!(task.apply(2, code_review_event(review)).is_err());

    let mut review = receipt(
        GateActor::IndependentReviewer,
        GateDecision::Approved,
        &task_uid,
    );
    review.subject_sha256 = code_sha.clone();
    review.reviewer_run_id = review.author_run_id.clone();
    assert!(task.apply(2, code_review_event(review)).is_err());

    let mut review = receipt(
        GateActor::IndependentReviewer,
        GateDecision::Approved,
        &task_uid,
    );
    review.subject_sha256 = code_sha.clone();
    task.apply(2, code_review_event(review)).unwrap();
    task.apply(
        task.revision,
        TaskEvent::RuntimeQaUnavailable {
            reason: "No approved startup recipe is available".into(),
        },
    )
    .unwrap();
    let blocked_qa = task.qa_execution.as_ref().unwrap();
    assert_eq!(blocked_qa.status, QaExecutionStatusV1::Blocked);
    assert!(blocked_qa.request.is_none());
    task.validate().unwrap();
    let request = qa_request(&task);
    assert_ne!(request.code_head_sha, request.complete_diff_hash);
    let mut unbound_request = request.clone();
    unbound_request.target_id = None;
    // Replay must keep accepting targetless request events written before the
    // target-binding requirement; new persisted events are checked by the store.
    task.apply(
        task.revision,
        TaskEvent::RuntimeQaRequested(unbound_request),
    )
    .unwrap();
    assert_eq!(
        task.qa_execution
            .as_ref()
            .and_then(|state| state.request.as_ref())
            .and_then(|request| request.target_id.as_deref()),
        None
    );
    task.apply(
        task.revision,
        TaskEvent::RuntimeQaRequested(request.clone()),
    )
    .unwrap();
    let observed_revision = task.revision;
    let mut invalid_retry = task.clone();
    assert!(
        invalid_retry
            .apply(
                observed_revision,
                TaskEvent::RuntimeQaScenarioObservationsProvided {
                    request_id: id(),
                    observations: "Observed submit control".into(),
                }
            )
            .is_err()
    );
    task.apply(
        observed_revision,
        TaskEvent::RuntimeQaScenarioObservationsProvided {
            request_id: request.qa_run_id.clone(),
            observations: "  Observed submit control  ".into(),
        },
    )
    .unwrap();
    let saved = serde_json::to_vec(&task).unwrap();
    let restored: TaskRecord = serde_json::from_slice(&saved).unwrap();
    let note = restored
        .qa_execution
        .as_ref()
        .unwrap()
        .scenario_observations
        .as_ref()
        .unwrap();
    assert_eq!(note.request_id, request.qa_run_id);
    assert_eq!(note.task_revision + 1, restored.revision);
    assert_eq!(note.text, "Observed submit control");
    let mut stale_observation = restored.clone();
    stale_observation
        .qa_execution
        .as_mut()
        .unwrap()
        .scenario_observations
        .as_mut()
        .unwrap()
        .task_revision -= 1;
    assert!(stale_observation.validate().is_err());
    // Revising an undispatched proposal preserves all reviewed inputs and isolates old approvals.
    let mut revised_task = task.clone();
    let mut replacement = request.clone();
    replacement.qa_run_id = id();
    replacement.execution_session_id = id();
    let revise = |request| TaskEvent::RuntimeQaScenarioRevisionRequested {
        request: Box::new(request),
        previous_proposal_sha256: "5".repeat(64),
        feedback: "Open the staged repository using the folder picker.".into(),
    };
    let mut duplicate_new_ids = replacement.clone();
    duplicate_new_ids.execution_session_id = duplicate_new_ids.qa_run_id.clone();
    assert!(
        revised_task
            .clone()
            .apply(revised_task.revision, revise(duplicate_new_ids))
            .is_err()
    );
    let mut swapped_ids = replacement.clone();
    swapped_ids.qa_run_id = request.execution_session_id.clone();
    swapped_ids.execution_session_id = request.qa_run_id.clone();
    assert!(
        revised_task
            .clone()
            .apply(revised_task.revision, revise(swapped_ids))
            .is_err()
    );
    let mut changed = replacement.clone();
    changed.build_artifact_sha256 = "9".repeat(64);
    assert!(
        revised_task
            .apply(revised_task.revision, revise(changed))
            .is_err()
    );
    revised_task
        .apply(revised_task.revision, revise(replacement.clone()))
        .unwrap();
    let revised = revised_task.qa_execution.as_ref().unwrap();
    assert_eq!(revised.request.as_ref(), Some(&replacement));
    assert!(
        revised
            .scenario_feedback
            .as_deref()
            .unwrap()
            .contains("folder picker")
    );
    assert_eq!(revised.status, QaExecutionStatusV1::Pending);
    assert!(revised.scenario_observations.is_none());
    assert!(
        revised_task
            .apply(
                revised_task.revision,
                TaskEvent::RuntimeQaWorkerStarted {
                    request_id: request.qa_run_id.clone()
                }
            )
            .is_err()
    );
    let mut interrupted = task.clone();
    interrupted
        .apply(
            interrupted.revision,
            TaskEvent::RuntimeQaWorkerStarted {
                request_id: request.qa_run_id.clone(),
            },
        )
        .unwrap();
    assert!(
        interrupted
            .qa_execution
            .as_ref()
            .unwrap()
            .scenario_observations
            .is_none()
    );
    assert!(
        interrupted
            .apply(interrupted.revision, revise(replacement.clone()))
            .is_err()
    );
    interrupted
        .apply(
            interrupted.revision,
            TaskEvent::RuntimeQaBlocked {
                request_id: request.qa_run_id.clone(),
                reason: "runtime QA outcome: InfrastructureBlocked".into(),
                result_sha256: Some("6".repeat(64)),
                evidence_manifest_sha256: Some("7".repeat(64)),
            },
        )
        .unwrap();
    assert!(
        interrupted
            .qa_execution
            .as_ref()
            .unwrap()
            .scenario_observations
            .is_none()
    );
    interrupted
        .apply(interrupted.revision, revise(replacement.clone()))
        .unwrap();
    interrupted.validate().unwrap();
    let fresh = interrupted.qa_execution.as_ref().unwrap();
    assert_eq!(fresh.request.as_ref(), Some(&replacement));
    assert_eq!(fresh.status, QaExecutionStatusV1::Pending);
    assert!(fresh.dispatch_task_revision.is_none() && fresh.result_sha256.is_none());

    let mut evidence_blocked = task.clone();
    evidence_blocked
        .apply(
            evidence_blocked.revision,
            TaskEvent::RuntimeQaWorkerStarted {
                request_id: request.qa_run_id.clone(),
            },
        )
        .unwrap();
    evidence_blocked
        .apply(
            evidence_blocked.revision,
            TaskEvent::RuntimeQaBlocked {
                request_id: request.qa_run_id.clone(),
                reason: "QA assertion cannot pass without observed evidence".into(),
                result_sha256: None,
                evidence_manifest_sha256: None,
            },
        )
        .unwrap();
    let mut recovery_request = request.clone();
    recovery_request.qa_run_id = id();
    recovery_request.execution_session_id = id();
    evidence_blocked
        .apply(evidence_blocked.revision, revise(recovery_request.clone()))
        .unwrap();
    let recovered = evidence_blocked.qa_execution.as_ref().unwrap();
    assert_eq!(recovered.status, QaExecutionStatusV1::Pending);
    assert_eq!(recovered.request.as_ref(), Some(&recovery_request));
    assert!(recovered.dispatch_task_revision.is_none());
    assert!(recovered.result_sha256.is_none() && recovered.evidence_manifest_sha256.is_none());
    evidence_blocked.validate().unwrap();

    let mut desktop_incomplete = task.clone();
    let mut desktop_request = request.clone();
    desktop_request.relevant_platforms = vec![crate::runtime_qa::QaPlatform::LinuxDesktop];
    desktop_incomplete.qa_execution.as_mut().unwrap().request = Some(desktop_request.clone());
    desktop_incomplete
        .apply(
            desktop_incomplete.revision,
            TaskEvent::RuntimeQaWorkerStarted {
                request_id: desktop_request.qa_run_id.clone(),
            },
        )
        .unwrap();
    desktop_incomplete
        .apply(
            desktop_incomplete.revision,
            TaskEvent::RuntimeQaBlocked {
                request_id: desktop_request.qa_run_id.clone(),
                reason: "runtime QA outcome: Incomplete".into(),
                result_sha256: Some("6".repeat(64)),
                evidence_manifest_sha256: Some("7".repeat(64)),
            },
        )
        .unwrap();
    let mut incomplete_replacement = desktop_request.clone();
    incomplete_replacement.qa_run_id = id();
    incomplete_replacement.execution_session_id = id();
    let revision_event = revise(incomplete_replacement.clone());
    let mut delayed_incomplete = desktop_incomplete.clone();
    delayed_incomplete.revision += 1;
    let delayed_error = delayed_incomplete
        .apply(delayed_incomplete.revision, revision_event.clone())
        .unwrap_err();
    assert!(delayed_error.contains("Incomplete report scenario revision is stale"));
    assert_eq!(
        delayed_incomplete.qa_execution.as_ref().unwrap().status,
        QaExecutionStatusV1::Blocked
    );
    assert!(
        desktop_incomplete
            .clone()
            .apply(desktop_incomplete.revision - 1, revision_event.clone())
            .is_err()
    );
    desktop_incomplete
        .apply(desktop_incomplete.revision, revision_event)
        .unwrap();
    let revised_incomplete = desktop_incomplete.qa_execution.as_ref().unwrap();
    assert_eq!(revised_incomplete.status, QaExecutionStatusV1::Pending);
    assert_eq!(
        revised_incomplete.request.as_ref(),
        Some(&incomplete_replacement)
    );
    assert!(revised_incomplete.dispatch_task_revision.is_none());

    let mut web_incomplete = task.clone();
    web_incomplete
        .apply(
            web_incomplete.revision,
            TaskEvent::RuntimeQaWorkerStarted {
                request_id: request.qa_run_id.clone(),
            },
        )
        .unwrap();
    web_incomplete
        .apply(
            web_incomplete.revision,
            TaskEvent::RuntimeQaBlocked {
                request_id: request.qa_run_id.clone(),
                reason: "runtime QA outcome: Incomplete".into(),
                result_sha256: Some("6".repeat(64)),
                evidence_manifest_sha256: Some("7".repeat(64)),
            },
        )
        .unwrap();
    let mut web_replacement = request.clone();
    web_replacement.qa_run_id = id();
    web_replacement.execution_session_id = id();
    assert!(
        web_incomplete
            .apply(web_incomplete.revision, revise(web_replacement))
            .is_err()
    );

    let mut unrelated_block = task.clone();
    unrelated_block
        .apply(
            unrelated_block.revision,
            TaskEvent::RuntimeQaWorkerStarted {
                request_id: request.qa_run_id.clone(),
            },
        )
        .unwrap();
    unrelated_block
        .apply(
            unrelated_block.revision,
            TaskEvent::RuntimeQaBlocked {
                request_id: request.qa_run_id.clone(),
                reason: "another worker failure".into(),
                result_sha256: None,
                evidence_manifest_sha256: None,
            },
        )
        .unwrap();
    assert!(
        unrelated_block
            .apply(unrelated_block.revision, revise(recovery_request))
            .is_err()
    );

    let mut stale_head = request.clone();
    stale_head.code_head_sha = request.complete_diff_hash.clone();
    assert!(
        task.apply(task.revision, TaskEvent::RuntimeQaRequested(stale_head))
            .is_err()
    );
    let mut stale_diff = request.clone();
    stale_diff.complete_diff_hash = "9".repeat(64);
    assert!(
        task.apply(task.revision, TaskEvent::RuntimeQaRequested(stale_diff))
            .is_err()
    );
    let qa_event = completed_qa_event(&task, &request);
    let mut diff_bound_report = qa_event.clone();
    if let TaskEvent::RuntimeQaCompleted { receipt, .. } = &mut diff_bound_report {
        receipt.subject_sha256 = request.code_head_sha.clone();
    }
    assert!(task.apply(task.revision, diff_bound_report).is_err());
    task.apply(task.revision, qa_event).unwrap();
    assert!(
        task.clone()
            .apply(task.revision, revise(incomplete_replacement))
            .is_err()
    );
    assert!(
        task.qa_execution
            .as_ref()
            .unwrap()
            .scenario_observations
            .is_none()
    );
    let proposal = crate::harness::prompt_catalog::SpecDeltaV1 {
        deltas: vec![crate::harness::prompt_catalog::SpecChangeV1 {
            requirement_id: "FR-1".into(),
            old: "- **FR-1** current behavior".into(),
            new: "- **FR-1** verified behavior".into(),
            classification: crate::harness::prompt_catalog::DeltaClassification::CurrentTruth,
            evidence: vec!["runtime-qa:run-1".into()],
            approval_effect: crate::harness::prompt_catalog::ApprovalEffect::RequiresUserApproval,
            followup_task_ids: Vec::new(),
        }],
    };
    let proposal_json = serde_json::to_string(&proposal).unwrap();
    let proposal_sha256 = format!("{:x}", sha2::Sha256::digest(proposal_json.as_bytes()));
    let blocker = TaskEvent::SpecReconciliationBlocked {
        reason: "The reconciler proposed a behavior change that needs review.".into(),
        proposal_sha256: proposal_sha256.clone(),
        spec_sha256: "8".repeat(64),
        proposal_json: Some(proposal_json.clone()),
    };
    task.apply(task.revision, blocker).unwrap();
    assert_eq!(task.phase, TaskPhase::AwaitingSpecReconciliation);
    assert!(task.spec_reconciliation_blocker.is_some());
    assert_eq!(
        task.spec_reconciliation_proposal_json.as_deref(),
        Some(proposal_json.as_str())
    );
    let correction = |current_spec_sha256: String, proposal_sha256: String| {
        TaskEvent::SpecReconciliationCorrectionRequested {
            current_spec_sha256,
            proposal_sha256,
        }
    };
    let mut wrong_spec = task.clone();
    assert!(
        wrong_spec
            .apply(
                task.revision,
                correction("9".repeat(64), proposal_sha256.clone())
            )
            .is_err()
    );
    let mut wrong_proposal = task.clone();
    assert!(
        wrong_proposal
            .apply(task.revision, correction("8".repeat(64), "9".repeat(64)))
            .is_err()
    );
    let mut missing_saved_json = task.clone();
    missing_saved_json.spec_reconciliation_proposal_json = None;
    assert!(
        missing_saved_json
            .apply(
                task.revision,
                correction("8".repeat(64), proposal_sha256.clone())
            )
            .is_err()
    );
    let mut corrected = task.clone();
    assert!(corrected.parent_task_uid.is_some());
    corrected
        .apply(
            task.revision,
            correction("8".repeat(64), proposal_sha256.clone()),
        )
        .unwrap();
    assert!(corrected.spec_reconciliation_blocker.is_none());
    assert!(corrected.spec_reconciliation_proposal_json.is_none());
    assert!(corrected.spec_reconciliation.is_none());
    let mut invalid_retry = task.clone();
    assert!(
        invalid_retry
            .apply(
                task.revision,
                TaskEvent::SpecReconciliationRetry {
                    current_spec_sha256: "8".repeat(64),
                },
            )
            .is_err()
    );
    task.apply(
        task.revision,
        TaskEvent::SpecReconciliationRetry {
            current_spec_sha256: "9".repeat(64),
        },
    )
    .unwrap();
    assert!(task.spec_reconciliation_blocker.is_none());
    assert!(task.spec_reconciliation_proposal_json.is_none());
    let size_reason = "approved-task evidence exceeds the SpecReconciler prompt limit";
    let size_blocker_sha256 = format!("{:x}", sha2::Sha256::digest(size_reason.as_bytes()));
    task.apply(
        task.revision,
        TaskEvent::SpecReconciliationBlocked {
            reason: size_reason.into(),
            proposal_sha256: size_blocker_sha256.clone(),
            spec_sha256: "9".repeat(64),
            proposal_json: None,
        },
    )
    .unwrap();
    task.apply(
        task.revision,
        TaskEvent::SpecReconciliationSizePreflightRetry {
            current_spec_sha256: "9".repeat(64),
            blocker_sha256: size_blocker_sha256.clone(),
        },
    )
    .unwrap();
    assert!(task.spec_reconciliation_blocker.is_none());
    task.apply(
        task.revision,
        TaskEvent::SpecReconciliationBlocked {
            reason: size_reason.into(),
            proposal_sha256: size_blocker_sha256.clone(),
            spec_sha256: "9".repeat(64),
            proposal_json: None,
        },
    )
    .unwrap();
    let mut invalid_retry = task.clone();
    assert!(
        invalid_retry
            .apply(
                task.revision,
                TaskEvent::SpecReconciliationSizePreflightRetry {
                    current_spec_sha256: "8".repeat(64),
                    blocker_sha256: size_blocker_sha256.clone(),
                },
            )
            .is_err()
    );
    let mut invalid_retry = task.clone();
    invalid_retry.spec_reconciliation_proposal_json = Some(proposal_json);
    assert!(
        invalid_retry
            .apply(
                task.revision,
                TaskEvent::SpecReconciliationSizePreflightRetry {
                    current_spec_sha256: "9".repeat(64),
                    blocker_sha256: size_blocker_sha256,
                },
            )
            .is_err()
    );
    let raw_schema_error = "unknown field `schema_version`, expected `deltas` at line 2 column 18";
    let mut legacy_schema_blocker = task.clone();
    legacy_schema_blocker.spec_reconciliation_blocker = Some(format!(
        "SpecReconciler did not complete: {raw_schema_error}"
    ));
    legacy_schema_blocker.spec_reconciliation_proposal_sha256 = Some(format!(
        "{:x}",
        sha2::Sha256::digest(raw_schema_error.as_bytes())
    ));
    legacy_schema_blocker.spec_reconciliation_spec_sha256 = Some("9".repeat(64));
    legacy_schema_blocker.spec_reconciliation_proposal_json = None;
    let digest = legacy_schema_blocker
        .spec_reconciliation_proposal_sha256
        .clone()
        .unwrap();
    let mut changed_spec_schema_blocker = legacy_schema_blocker.clone();
    assert!(
        changed_spec_schema_blocker
            .apply(
                changed_spec_schema_blocker.revision,
                TaskEvent::SpecReconciliationSizePreflightRetry {
                    current_spec_sha256: "8".repeat(64),
                    blocker_sha256: digest.clone(),
                },
            )
            .is_err()
    );
    legacy_schema_blocker
        .apply(
            legacy_schema_blocker.revision,
            TaskEvent::SpecReconciliationSizePreflightRetry {
                current_spec_sha256: "9".repeat(64),
                blocker_sha256: digest.clone(),
            },
        )
        .unwrap();
    assert!(legacy_schema_blocker.spec_reconciliation_blocker.is_none());

    let mut repeated_schema_blocker = task.clone();
    repeated_schema_blocker.spec_reconciliation_blocker = Some(format!(
        "SpecReconciler schema-envelope recovery already attempted: {raw_schema_error}"
    ));
    repeated_schema_blocker.spec_reconciliation_proposal_sha256 = Some(digest.clone());
    repeated_schema_blocker.spec_reconciliation_spec_sha256 = Some("9".repeat(64));
    repeated_schema_blocker.spec_reconciliation_proposal_json = None;
    assert!(
        repeated_schema_blocker
            .apply(
                repeated_schema_blocker.revision,
                TaskEvent::SpecReconciliationSizePreflightRetry {
                    current_spec_sha256: "9".repeat(64),
                    blocker_sha256: digest,
                },
            )
            .is_err()
    );
    let spec = GateReceipt {
        receipt_uid: id(),
        subject_uid: task_uid,
        subject_sha256: code_sha,
        actor: GateActor::ApplicationPolicy,
        decision: GateDecision::Approved,
        recorded_at_unix_ms: 2,
        evidence_refs: vec!["specification/revision-2".into()],
        prompt_sha256: None,
        prompt_manifest: None,
        reviewer_run_id: None,
        author_run_id: None,
        reviewer_session_id: None,
        author_session_id: None,
    };
    assert!(
        task.apply(
            task.revision,
            TaskEvent::ReconcileSpec {
                receipt: spec.clone(),
                pr_work_item_uid: id(),
            },
        )
        .is_err()
    );
    task.apply(
        task.revision,
        TaskEvent::SubtaskReconciled { receipt: spec },
    )
    .unwrap();
    assert_eq!(task.phase, TaskPhase::Done);
    assert_eq!(task.pr_work_item_uid, None);
    task.validate().unwrap();
    assert!(task.apply(task.revision, TaskEvent::Cancel).is_err());
}

#[test]
fn typed_fresh_evidence_review_reenters_from_repairing_without_a_repair_attempt() {
    let task_uid = id();
    let mut task = TaskRecord {
        schema_version: 1,
        task_uid: task_uid.clone(),
        feature_uid: id(),
        planning_item_uid: None,
        task_spec_sha256: None,
        parent_task_uid: None,
        subtask_uids: Vec::new(),
        dependency_task_uids: Vec::new(),
        approved_requirement_ids: Vec::new(),
        phase: TaskPhase::Ready,
        revision: 0,
        approved_plan_sha256: "b".repeat(64),
        implementation_sha256: None,
        reviewed_code_head_sha: None,
        reviewed_code_subject_sha256: None,
        code_review: None,
        review_history: Vec::new(),
        repair_attempts: 0,
        consolidated_repair: None,
        corrective_plan: None,
        qa_correction_authorization: None,
        runtime_qa: None,
        qa_execution: None,
        spec_reconciliation: None,
        spec_reconciliation_blocker: None,
        spec_reconciliation_proposal_sha256: None,
        spec_reconciliation_spec_sha256: None,
        spec_reconciliation_proposal_json: None,
        pr_work_item_uid: None,
    };
    let code_sha = "c".repeat(64);
    task.apply(0, TaskEvent::Start).unwrap();
    task.apply(
        1,
        TaskEvent::ImplementationFinished {
            code_sha256: code_sha.clone(),
        },
    )
    .unwrap();
    let mut prior = receipt(
        GateActor::IndependentReviewer,
        GateDecision::ChangesRequested,
        &task_uid,
    );
    prior.subject_sha256 = code_sha.clone();
    let prior_reviewer_run = prior.reviewer_run_id.clone().unwrap();
    let prior_reviewer_session = prior.reviewer_session_id.clone().unwrap();
    let prior_receipt_sha = format!(
        "{:x}",
        sha2::Sha256::digest(serde_json::to_vec(&prior).unwrap())
    );
    let author_run = prior.author_run_id.clone().unwrap();
    let author_session = prior.author_session_id.clone().unwrap();
    let head = "1".repeat(40);
    let prior_subject = "2".repeat(64);
    task.apply(
        task.revision,
        TaskEvent::CodeReview {
            receipt: prior,
            reviewed_head_sha: head.clone(),
            review_subject_sha256: prior_subject.clone(),
        },
    )
    .unwrap();
    let repairing = task.clone();

    let mut next = receipt(
        GateActor::IndependentReviewer,
        GateDecision::Approved,
        &task_uid,
    );
    next.subject_sha256 = code_sha;
    next.author_run_id = Some(author_run);
    next.author_session_id = Some(author_session);
    while next.reviewer_run_id.as_deref() == Some(prior_reviewer_run.as_str()) {
        next.reviewer_run_id = Some(id());
    }
    while next.reviewer_session_id.as_deref() == Some(prior_reviewer_session.as_str()) {
        next.reviewer_session_id = Some(id());
    }
    let verification_sha = "f".repeat(64);
    next.evidence_refs
        .push("application-verification-results-v1".into());
    next.evidence_refs
        .push(format!("verification-sha256:{verification_sha}"));
    let retry = TaskEvent::ReviewEvidenceRetry {
        receipt: next.clone(),
        reviewed_head_sha: head.clone(),
        review_subject_sha256: "3".repeat(64),
        prior_receipt_sha256: prior_receipt_sha,
        prior_lifecycle_receipt_uid: repairing.code_review.as_ref().unwrap().receipt_uid.clone(),
        prior_review_subject_sha256: prior_subject,
        prior_reviewer_run_id: prior_reviewer_run,
        prior_reviewer_session_id: prior_reviewer_session,
        prior_outcome: crate::harness::prompt_catalog::ReviewOutcomeV1::ReviewUnable,
        prior_findings_count: 0,
        verification_sha256: verification_sha,
    };
    task.apply(task.revision, retry.clone()).unwrap();
    assert_eq!(task.phase, TaskPhase::AwaitingRuntimeQa);
    assert_eq!(task.repair_attempts, 0);
    assert!(
        task.apply(task.revision, retry).is_err(),
        "retry event replay must fail"
    );

    let mut spoof = next;
    spoof
        .evidence_refs
        .push("evidence-only-review-retry-v1:spoof".into());
    assert!(
        repairing
            .clone()
            .apply(
                repairing.revision,
                TaskEvent::CodeReview {
                    receipt: spoof,
                    reviewed_head_sha: head,
                    review_subject_sha256: "5".repeat(64),
                },
            )
            .is_err()
    );
}

#[test]
fn repair_cycles_and_review_history_are_bounded_and_replay_safe() {
    let task_uid = id();
    let mut task = TaskRecord {
        schema_version: 1,
        task_uid: task_uid.clone(),
        feature_uid: id(),
        planning_item_uid: None,
        task_spec_sha256: None,
        parent_task_uid: None,
        subtask_uids: Vec::new(),
        dependency_task_uids: Vec::new(),
        approved_requirement_ids: Vec::new(),
        phase: TaskPhase::Ready,
        revision: 0,
        approved_plan_sha256: "b".repeat(64),
        implementation_sha256: None,
        reviewed_code_head_sha: None,
        reviewed_code_subject_sha256: None,
        code_review: None,
        review_history: Vec::new(),
        repair_attempts: 0,
        consolidated_repair: None,
        corrective_plan: None,
        qa_correction_authorization: None,
        runtime_qa: None,
        qa_execution: None,
        spec_reconciliation: None,
        spec_reconciliation_blocker: None,
        spec_reconciliation_proposal_sha256: None,
        spec_reconciliation_spec_sha256: None,
        spec_reconciliation_proposal_json: None,
        pr_work_item_uid: None,
    };
    task.apply(0, TaskEvent::Start).unwrap();
    let mut code_sha = "c".repeat(64);
    task.apply(
        1,
        TaskEvent::ImplementationFinished {
            code_sha256: code_sha.clone(),
        },
    )
    .unwrap();
    let mut prior_receipt: Option<String> = None;
    for attempt in 0_u8..4 {
        let mut review = receipt(
            GateActor::IndependentReviewer,
            GateDecision::ChangesRequested,
            &task_uid,
        );
        review.subject_sha256 = code_sha.clone();
        if let Some(prior) = &prior_receipt {
            review.receipt_uid = prior.clone();
            assert!(
                task.apply(task.revision, code_review_event(review.clone()))
                    .is_err()
            );
            review.receipt_uid = id();
        }
        prior_receipt = Some(review.receipt_uid.clone());
        task.apply(task.revision, code_review_event(review))
            .unwrap();
        if attempt == 3 {
            assert!(task.apply(task.revision, TaskEvent::BeginRepair).is_err());
            let review = task.code_review.as_ref().unwrap().clone();
            let authorization = ConsolidatedRepairAuthorizationV1 {
                task_uid: task.task_uid.clone(),
                approved_plan_sha256: task.approved_plan_sha256.clone(),
                source_message_id: id(),
                source_context_sha256: "1".repeat(64),
                direction_decision_uid: id(),
                direction_revision: 1,
                direction_created_at_unix_ms: review.recorded_at_unix_ms + 1,
                direction_sha256: "2".repeat(64),
                review_receipt_uid: review.receipt_uid.clone(),
                review_subject_sha256: task.reviewed_code_subject_sha256.clone().unwrap(),
                review_diff_sha256: task.implementation_sha256.clone().unwrap(),
                reviewed_head_sha: task.reviewed_code_head_sha.clone().unwrap(),
                blocking_finding_ids: vec!["finding-1".into()],
                authorized_at_revision: task.revision,
                consumed: false,
                prior_review_bindings: Vec::new(),
                corrective_plan: None,
            };
            let mut stale = authorization.clone();
            stale.review_receipt_uid = id();
            assert!(
                task.clone()
                    .apply(
                        task.revision,
                        TaskEvent::ConsolidatedRepairAuthorized {
                            authorization: stale
                        },
                    )
                    .is_err()
            );
            task.apply(
                task.revision,
                TaskEvent::ConsolidatedRepairAuthorized { authorization },
            )
            .unwrap();
            let mut legacy = serde_json::to_value(&task).unwrap();
            assert!(
                legacy["consolidated_repair"]
                    .as_object()
                    .unwrap()
                    .contains_key("priorReviewBindings")
            );
            legacy["consolidated_repair"]
                .as_object_mut()
                .unwrap()
                .remove("priorReviewBindings");
            assert!(
                !legacy["consolidated_repair"]
                    .as_object()
                    .unwrap()
                    .contains_key("priorReviewBindings")
            );
            let restored: TaskRecord = serde_json::from_value(legacy).unwrap();
            restored.validate().unwrap();
            assert!(
                restored
                    .consolidated_repair
                    .unwrap()
                    .prior_review_bindings
                    .is_empty()
            );
            assert!(task.apply(task.revision, TaskEvent::BeginRepair).is_err());
            let subject = task.reviewed_code_subject_sha256.clone().unwrap();
            let head = task.reviewed_code_head_sha.clone().unwrap();
            assert!(
                task.apply(
                    task.revision,
                    TaskEvent::ConsolidatedRepairDispatchClaimed {
                        review_subject_sha256: "f".repeat(64),
                        reviewed_head_sha: head.clone(),
                        blocking_finding_ids: vec!["finding-1".into()],
                    },
                )
                .is_err()
            );
            task.apply(
                task.revision,
                TaskEvent::ConsolidatedRepairDispatchClaimed {
                    review_subject_sha256: subject,
                    reviewed_head_sha: head,
                    blocking_finding_ids: vec!["finding-1".into()],
                },
            )
            .unwrap();
            task.validate().unwrap();
            let mut legacy_claim = serde_json::to_value(&task).unwrap();
            assert!(
                legacy_claim["consolidated_repair"]
                    .as_object()
                    .unwrap()
                    .contains_key("priorReviewBindings")
            );
            legacy_claim["consolidated_repair"]
                .as_object_mut()
                .unwrap()
                .remove("priorReviewBindings");
            assert!(
                !legacy_claim["consolidated_repair"]
                    .as_object()
                    .unwrap()
                    .contains_key("priorReviewBindings")
            );
            let restored_claim: TaskRecord = serde_json::from_value(legacy_claim).unwrap();
            restored_claim.validate().unwrap();
            assert_eq!(restored_claim.repair_attempts, 3);
            assert!(
                task.apply(
                    task.revision,
                    TaskEvent::ConsolidatedRepairDispatchClaimed {
                        review_subject_sha256: task.reviewed_code_subject_sha256.clone().unwrap(),
                        reviewed_head_sha: task.reviewed_code_head_sha.clone().unwrap(),
                        blocking_finding_ids: vec!["finding-1".into()],
                    },
                )
                .is_err()
            );
            let history_len = task.review_history.len();
            task.apply(task.revision, TaskEvent::BeginConsolidatedRepair)
                .unwrap();
            task.validate().unwrap();
            assert_eq!(task.repair_attempts, 4);
            assert_eq!(task.review_history.len(), history_len);
            assert!(
                task.apply(task.revision, TaskEvent::BeginConsolidatedRepair)
                    .is_err()
            );

            let continued_diff = "9".repeat(64);
            task.apply(
                task.revision,
                TaskEvent::ImplementationFinished {
                    code_sha256: continued_diff.clone(),
                },
            )
            .unwrap();
            let mut continued_review = receipt(
                GateActor::IndependentReviewer,
                GateDecision::ChangesRequested,
                &task.task_uid,
            );
            continued_review.subject_sha256 = continued_diff.clone();
            let continued_head = "8".repeat(40);
            let continued_subject = "7".repeat(64);
            task.apply(
                task.revision,
                TaskEvent::CodeReview {
                    receipt: continued_review.clone(),
                    reviewed_head_sha: continued_head.clone(),
                    review_subject_sha256: continued_subject.clone(),
                },
            )
            .unwrap();
            let prior = task.consolidated_repair.as_ref().unwrap().clone();
            let mut prior_review_bindings = prior.prior_review_bindings.clone();
            prior_review_bindings.push(ConsolidatedRepairReviewBindingV1 {
                review_receipt_uid: prior.review_receipt_uid.clone(),
                review_subject_sha256: prior.review_subject_sha256.clone(),
                review_diff_sha256: prior.review_diff_sha256.clone(),
                reviewed_head_sha: prior.reviewed_head_sha.clone(),
            });
            let continued_authorization = ConsolidatedRepairAuthorizationV1 {
                task_uid: task.task_uid.clone(),
                approved_plan_sha256: task.approved_plan_sha256.clone(),
                source_message_id: id(),
                source_context_sha256: "3".repeat(64),
                direction_decision_uid: id(),
                direction_revision: 2,
                direction_created_at_unix_ms: continued_review.recorded_at_unix_ms + 1,
                direction_sha256: "4".repeat(64),
                review_receipt_uid: continued_review.receipt_uid.clone(),
                review_subject_sha256: continued_subject.clone(),
                review_diff_sha256: continued_diff.clone(),
                reviewed_head_sha: continued_head.clone(),
                blocking_finding_ids: vec!["finding-2".into()],
                authorized_at_revision: task.revision,
                consumed: false,
                prior_review_bindings,
                corrective_plan: None,
            };
            let mut replay = continued_authorization.clone();
            replay.review_subject_sha256 = prior.review_subject_sha256.clone();
            replay.review_diff_sha256 = prior.review_diff_sha256.clone();
            replay.reviewed_head_sha = prior.reviewed_head_sha.clone();
            replay.review_receipt_uid = prior.review_receipt_uid.clone();
            assert!(
                task.clone()
                    .apply(
                        task.revision,
                        TaskEvent::ConsolidatedRepairAuthorized {
                            authorization: replay
                        },
                    )
                    .is_err()
            );
            let mut no_progress = continued_authorization.clone();
            no_progress.review_subject_sha256 = prior.review_subject_sha256.clone();
            assert!(
                task.clone()
                    .apply(
                        task.revision,
                        TaskEvent::ConsolidatedRepairAuthorized {
                            authorization: no_progress
                        },
                    )
                    .is_err()
            );
            let mut replayed_direction = continued_authorization.clone();
            replayed_direction.direction_decision_uid = prior.direction_decision_uid.clone();
            assert!(
                task.clone()
                    .apply(
                        task.revision,
                        TaskEvent::ConsolidatedRepairAuthorized {
                            authorization: replayed_direction,
                        },
                    )
                    .is_err()
            );
            let mut replayed_message = continued_authorization.clone();
            replayed_message.source_message_id = prior.source_message_id.clone();
            assert!(
                task.clone()
                    .apply(
                        task.revision,
                        TaskEvent::ConsolidatedRepairAuthorized {
                            authorization: replayed_message,
                        },
                    )
                    .is_err()
            );
            let mut stale_direction_revision = continued_authorization.clone();
            stale_direction_revision.direction_revision = prior.direction_revision;
            assert!(
                task.clone()
                    .apply(
                        task.revision,
                        TaskEvent::ConsolidatedRepairAuthorized {
                            authorization: stale_direction_revision,
                        },
                    )
                    .is_err()
            );
            task.apply(
                task.revision,
                TaskEvent::ConsolidatedRepairAuthorized {
                    authorization: continued_authorization,
                },
            )
            .unwrap();
            let mut exhausted = task.clone();
            exhausted.review_history.resize(8, continued_review);
            assert!(!exhausted.can_receive_consolidated_repair_approval());
            break;
        }
        task.apply(task.revision, TaskEvent::BeginRepair).unwrap();
        code_sha = format!("{}{}", (b'd' + attempt) as char, "e".repeat(63));
        task.apply(
            task.revision,
            TaskEvent::ImplementationFinished {
                code_sha256: code_sha.clone(),
            },
        )
        .unwrap();
    }
    assert_eq!(task.repair_attempts, 4);
    assert!(task.repair_budget_exhausted());
    assert_eq!(task.review_history.len(), 5);
}
