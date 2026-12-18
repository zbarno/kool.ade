use super::{
    LegacyChecklistRetryContext, corrective_review_subject_is_fresh, has_legacy_checklist,
    legacy_checklist_retry_is_authorized,
};
use crate::core::lifecycle::{GateActor, GateDecision, GateReceipt, TaskPhase, TaskRecord};

#[test]
fn only_consumed_checklist_evidence_marks_a_legacy_receipt() {
    let mut receipt = super::super::super::tests::receipt();
    receipt.requirements = vec!["direction_item=ordinary acceptance criterion".into()];
    assert!(!has_legacy_checklist(&receipt));

    receipt
        .evidence_ids
        .push("validated-repair-checklist-v1".into());
    assert!(has_legacy_checklist(&receipt));

    receipt.requirements = vec!["direction_item=00000000-0000-4000-8000-000000000021/1".into()];
    assert!(!has_legacy_checklist(&receipt));
}

#[test]
fn legacy_checklist_receipt_needs_a_current_matrix_and_authorized_same_head_retry() {
    let mut receipt = super::super::super::tests::receipt();
    receipt
        .evidence_ids
        .push("validated-repair-checklist-v1".into());
    receipt.requirements = vec!["ordinary criterion".into()];

    assert!(!legacy_checklist_retry_is_authorized(
        LegacyChecklistRetryContext {
            receipt: &receipt,
            complete_current_matrix: true,
            authorized_arbitration: false,
            retry_prior_matches: true,
            head_sha: &receipt.head_sha,
            diff_hash: &receipt.diff_hash,
            subject_hash: "changed-subject",
            review_evidence_sha256: "changed-evidence",
            has_application_verification: true,
        }
    ));
    receipt.verdict.pass = false;
    receipt.verdict.outcome = Some(crate::harness::prompt_catalog::ReviewOutcomeV1::ReviewUnable);
    assert!(!legacy_checklist_retry_is_authorized(
        LegacyChecklistRetryContext {
            receipt: &receipt,
            complete_current_matrix: false,
            authorized_arbitration: true,
            retry_prior_matches: true,
            head_sha: &receipt.head_sha,
            diff_hash: &receipt.diff_hash,
            subject_hash: "changed-subject",
            review_evidence_sha256: "changed-evidence",
            has_application_verification: true,
        }
    ));
    assert!(!legacy_checklist_retry_is_authorized(
        LegacyChecklistRetryContext {
            receipt: &receipt,
            complete_current_matrix: true,
            authorized_arbitration: false,
            retry_prior_matches: false,
            head_sha: &receipt.head_sha,
            diff_hash: &receipt.diff_hash,
            subject_hash: "changed-subject",
            review_evidence_sha256: "changed-evidence",
            has_application_verification: true,
        }
    ));
    assert!(legacy_checklist_retry_is_authorized(
        LegacyChecklistRetryContext {
            receipt: &receipt,
            complete_current_matrix: true,
            authorized_arbitration: true,
            retry_prior_matches: false,
            head_sha: &receipt.head_sha,
            diff_hash: &receipt.diff_hash,
            subject_hash: "changed-subject",
            review_evidence_sha256: "changed-evidence",
            has_application_verification: false,
        }
    ));
    assert!(legacy_checklist_retry_is_authorized(
        LegacyChecklistRetryContext {
            receipt: &receipt,
            complete_current_matrix: true,
            authorized_arbitration: false,
            retry_prior_matches: true,
            head_sha: &receipt.head_sha,
            diff_hash: &receipt.diff_hash,
            subject_hash: "changed-subject",
            review_evidence_sha256: "changed-evidence",
            has_application_verification: true,
        }
    ));
}

#[test]
fn terminal_rejection_allows_only_a_fresh_corrective_review_subject() {
    use crate::core::lifecycle::{CorrectivePlanItemV1, CorrectivePlanV1};

    let mut receipt = super::super::super::tests::receipt();
    receipt.author_run_id = "00000000-0000-4000-8000-000000000041".into();
    receipt.author_session_id = "00000000-0000-4000-8000-000000000042".into();
    receipt.reviewer_run_id = "00000000-0000-4000-8000-000000000043".into();
    receipt.reviewer_session_id = "00000000-0000-4000-8000-000000000044".into();
    receipt.head_sha = "a".repeat(40);
    receipt.diff_hash = "b".repeat(64);
    receipt.subject_hash = "c".repeat(64);
    let plan = CorrectivePlanV1 {
        decision_uid: "00000000-0000-4000-8000-000000000045".into(),
        source_message_id: "synthetic-message".into(),
        source_context_sha256: "d".repeat(64),
        direction_sha256: "e".repeat(64),
        task_spec_sha256: "f".repeat(64),
        approved_plan_sha256: "1".repeat(64),
        rejected_head_sha: receipt.head_sha.clone(),
        rejected_diff_sha256: receipt.diff_hash.clone(),
        rejected_subject_sha256: receipt.subject_hash.clone(),
        rejected_receipt_uid: "00000000-0000-4000-8000-000000000046".into(),
        blocking_finding_ids: vec!["finding-synthetic".into()],
        prior_review_bindings: Vec::new(),
        prior_grant: crate::core::lifecycle::ConsolidatedRepairAuthorizationV1 {
            task_uid: receipt.task_uid.clone(),
            approved_plan_sha256: "1".repeat(64),
            source_message_id: "prior-message".into(),
            source_context_sha256: "2".repeat(64),
            direction_decision_uid: "00000000-0000-4000-8000-000000000047".into(),
            direction_revision: 1,
            direction_created_at_unix_ms: 1,
            direction_sha256: "3".repeat(64),
            review_receipt_uid: "00000000-0000-4000-8000-000000000048".into(),
            review_subject_sha256: "4".repeat(64),
            review_diff_sha256: "5".repeat(64),
            reviewed_head_sha: "6".repeat(40),
            blocking_finding_ids: vec!["finding-prior".into()],
            authorized_at_revision: 1,
            consumed: true,
            prior_review_bindings: Vec::new(),
            corrective_plan: None,
        },
        items: vec![
            CorrectivePlanItemV1 {
                item_uid: "00000000-0000-4000-8000-000000000049".into(),
                instruction: "Address the rejected change".into(),
            },
            CorrectivePlanItemV1 {
                item_uid: "00000000-0000-4000-8000-000000000050".into(),
                instruction: "Keep application checks bound".into(),
            },
        ],
        failed_checklist: None,
    };

    assert_ne!(receipt.author_run_id, receipt.reviewer_run_id);
    assert_ne!(receipt.author_session_id, receipt.reviewer_session_id);
    assert!(corrective_review_subject_is_fresh(
        &receipt,
        &plan,
        &"7".repeat(40),
        &"8".repeat(64),
        &"9".repeat(64),
    ));
    assert!(!corrective_review_subject_is_fresh(
        &receipt,
        &plan,
        &receipt.head_sha,
        &"8".repeat(64),
        &"9".repeat(64),
    ));
    assert!(!corrective_review_subject_is_fresh(
        &receipt,
        &plan,
        &"7".repeat(40),
        &receipt.diff_hash,
        &"9".repeat(64),
    ));
    assert!(!corrective_review_subject_is_fresh(
        &receipt,
        &plan,
        &"7".repeat(40),
        &"8".repeat(64),
        &receipt.subject_hash,
    ));
}

#[test]
fn negative_recovery_requires_the_exact_recorded_lifecycle_gate() {
    let mut receipt = super::super::super::tests::receipt();
    receipt.verdict.pass = false;
    receipt.verdict.outcome =
        Some(crate::harness::prompt_catalog::ReviewOutcomeV1::BlockingFindings);
    let lifecycle_task_uid = "00000000-0000-4000-8000-000000000008";
    let gate = GateReceipt {
        receipt_uid: "00000000-0000-4000-8000-000000000009".into(),
        subject_uid: lifecycle_task_uid.into(),
        subject_sha256: receipt.diff_hash.clone(),
        actor: GateActor::IndependentReviewer,
        decision: GateDecision::ChangesRequested,
        recorded_at_unix_ms: 1,
        evidence_refs: receipt.evidence_ids.clone(),
        prompt_sha256: None,
        prompt_manifest: None,
        reviewer_run_id: Some(receipt.reviewer_run_id.clone()),
        author_run_id: Some(receipt.author_run_id.clone()),
        reviewer_session_id: Some(receipt.reviewer_session_id.clone()),
        author_session_id: Some(receipt.author_session_id.clone()),
    };
    let task = TaskRecord {
        schema_version: 1,
        task_uid: lifecycle_task_uid.into(),
        feature_uid: receipt.feature_uid.clone(),
        planning_item_uid: Some(receipt.task_uid.clone()),
        task_spec_sha256: None,
        parent_task_uid: None,
        subtask_uids: vec![],
        dependency_task_uids: vec![],
        approved_requirement_ids: vec![],
        phase: TaskPhase::Repairing,
        revision: 1,
        approved_plan_sha256: "b".repeat(64),
        implementation_sha256: Some(receipt.diff_hash.clone()),
        reviewed_code_head_sha: Some(receipt.head_sha.clone()),
        reviewed_code_subject_sha256: Some(receipt.subject_hash.clone()),
        code_review: Some(gate.clone()),
        review_history: vec![gate],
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
    assert!(super::super::super::has_recorded_failed_review_gate(
        &task, &receipt
    ));

    let mut missing_history = task.clone();
    missing_history.review_history.clear();
    assert!(!super::super::super::has_recorded_failed_review_gate(
        &missing_history,
        &receipt,
    ));
    let mut stale = receipt.clone();
    stale.reviewer_session_id = "00000000-0000-4000-8000-000000000099".into();
    assert!(!super::super::super::has_recorded_failed_review_gate(
        &task, &stale,
    ));
}
