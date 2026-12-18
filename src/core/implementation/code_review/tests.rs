use super::*;
use crate::core::implementation::code_review::receipt::uses_current_prompt;

#[test]
fn replacing_a_receipt_after_validation_invalidates_the_handoff_proof() {
    let validated_bytes = br#"{"verdict":"approved"}"#;
    let proof = VerifiedReviewProof {
        lifecycle_binding: None,
        receipt_sha256: digest(validated_bytes),
        task_uid: "00000000-0000-4000-8000-000000000001".into(),
        subject_hash: "a".repeat(64),
        head_sha: "head".into(),
        diff_hash: "b".repeat(64),
        author_run_id: "00000000-0000-4000-8000-000000000002".into(),
        author_session_id: "00000000-0000-4000-8000-000000000003".into(),
    };
    assert!(ensure_review_receipt_bytes(&proof, validated_bytes).is_ok());
    assert!(ensure_review_receipt_bytes(&proof, br#"{"verdict":"changes_requested"}"#).is_err());
}

#[test]
fn cached_review_evidence_must_match_the_freshly_built_manifest_exactly() {
    let current = [
        "validated-repair-checklist-v1".to_owned(),
        "diff-0".to_owned(),
        "verified-test-report-0".to_owned(),
        "application-verification-results-v1".to_owned(),
    ]
    .into_iter()
    .collect();
    let exact = vec![
        "validated-repair-checklist-v1".to_owned(),
        "diff-0".to_owned(),
        "verified-test-report-0".to_owned(),
        "application-verification-results-v1".to_owned(),
    ];
    assert!(receipt::has_exact_evidence_set(&exact, &current));

    let missing_item = vec![
        "validated-repair-checklist-v1".to_owned(),
        "diff-0".to_owned(),
        "verified-test-report-0".to_owned(),
    ];
    assert!(!receipt::has_exact_evidence_set(&missing_item, &current));

    let duplicate_item = vec![
        "validated-repair-checklist-v1".to_owned(),
        "diff-0".to_owned(),
        "verified-test-report-0".to_owned(),
        "application-verification-results-v1".to_owned(),
        "application-verification-results-v1".to_owned(),
    ];
    assert!(!receipt::has_exact_evidence_set(&duplicate_item, &current));
}

#[allow(clippy::too_many_arguments)]
fn same_code_failed_review_requires_manager_resolution(
    receipt: &CodeReviewReceiptV1,
    base_sha: &str,
    head_sha: &str,
    diff_hash: &str,
    current_subject_hash: &str,
    current_review_evidence_sha256: &str,
    current_evidence_ids: &[&str],
    authorized_arbitration: bool,
) -> bool {
    super::receipt::same_code_failed_review_requires_manager_resolution(
        receipt,
        receipt::ReviewRetryEvidence {
            base_sha,
            head_sha,
            diff_hash,
            subject_hash: current_subject_hash,
            evidence_sha256: current_review_evidence_sha256,
            evidence_ids: current_evidence_ids,
            authorized_arbitration,
        },
    )
}

#[path = "tests/persisted_v1_retry.rs"]
mod persisted_v1_retry;
#[path = "tests/reviewer_failure.rs"]
mod reviewer_failure;

pub(super) fn receipt() -> CodeReviewReceiptV1 {
    receipt_for_role(crate::harness::prompt_catalog::PromptRole::CodeReviewer)
}

fn receipt_for_role(role: crate::harness::prompt_catalog::PromptRole) -> CodeReviewReceiptV1 {
    use crate::harness::prompt_catalog::{
        EvidenceConfidentiality, EvidenceItem, EvidenceOrigin, RoleInputV1, RolePayloadV1,
    };
    let subject_hash = "a".repeat(64);
    let rendered = crate::harness::prompt_catalog::render(&RoleInputV1 {
        role,
        workspace_uid: "workspace-1".into(),
        feature_uid: "00000000-0000-4000-8000-000000000001".into(),
        task_uid: Some("00000000-0000-4000-8000-000000000002".into()),
        original_goal: "Implement a bounded behavior".into(),
        approved_spec_ref: Some("spec-v1".into()),
        approved_spec_hash: Some("b".repeat(64)),
        decision_refs: Vec::new(),
        evidence_manifest: vec![EvidenceItem {
            id: "verified-test-report-0".into(),
            workspace_uid: "workspace-1".into(),
            origin: EvidenceOrigin::Application,
            confidentiality: EvidenceConfidentiality::WorkspacePrivate,
            source: "validated test report".into(),
            content: "all required checks passed".into(),
        }],
        execution_policy_ref: "review/read-only/v1".into(),
        output_schema_version: role.output_schema_version().into(),
        payload: RolePayloadV1::Review {
            subject_revision: "base...head".into(),
            subject_hash: subject_hash.clone(),
            author_run_id: "00000000-0000-4000-8000-000000000003".into(),
            reviewer_run_id: "00000000-0000-4000-8000-000000000004".into(),
            author_session_id: Some("00000000-0000-4000-8000-000000000005".into()),
            reviewer_session_id: Some("00000000-0000-4000-8000-000000000006".into()),
            requirements_matrix: vec!["AC-1".into()],
            explicit_exclusions: Vec::new(),
        },
    })
    .unwrap();
    CodeReviewReceiptV1 {
        schema_version: 1,
        task_uid: "00000000-0000-4000-8000-000000000002".into(),
        feature_uid: "00000000-0000-4000-8000-000000000001".into(),
        subject_hash: subject_hash.clone(),
        diff_hash: "c".repeat(64),
        base_sha: "d".repeat(40),
        head_sha: "e".repeat(40),
        author_run_id: "00000000-0000-4000-8000-000000000003".into(),
        author_session_id: "00000000-0000-4000-8000-000000000005".into(),
        reviewer_run_id: "00000000-0000-4000-8000-000000000004".into(),
        reviewer_session_id: "00000000-0000-4000-8000-000000000006".into(),
        prompt: rendered.manifest,
        requirements: vec!["AC-1".into()],
        affected_paths: Vec::new(),
        evidence_ids: vec!["verified-test-report-0".into()],
        review_evidence_sha256: "e".repeat(64),
        verdict: crate::harness::prompt_catalog::ReviewVerdictV1 {
            subject_hash,
            examined_files: Vec::new(),
            tested_evidence_ids: vec!["verified-test-report-0".into()],
            unexamined_areas: Vec::new(),
            pass: true,
            outcome: Some(crate::harness::prompt_catalog::ReviewOutcomeV1::Pass),
            coverage: vec![crate::harness::prompt_catalog::CoverageV1 {
                checklist_observation: None,
                requirement: "AC-1".into(),
                status: crate::harness::prompt_catalog::CoverageStatus::Pass,
                evidence: vec!["verified-test-report-0".into()],
            }],
            findings: Vec::new(),
            untested: Vec::new(),
        },
    }
}

#[test]
fn retry_skips_only_the_exact_failed_receipt_already_recorded_by_lifecycle() {
    use crate::core::lifecycle::{GateActor, GateDecision, GateReceipt, TaskPhase, TaskRecord};

    let mut receipt = receipt();
    receipt.verdict.pass = false;
    receipt.verdict.outcome =
        Some(crate::harness::prompt_catalog::ReviewOutcomeV1::BlockingFindings);
    let task = TaskRecord {
        schema_version: 1,
        task_uid: "00000000-0000-4000-8000-000000000008".into(),
        feature_uid: receipt.feature_uid.clone(),
        planning_item_uid: Some(receipt.task_uid.clone()),
        task_spec_sha256: None,
        parent_task_uid: None,
        subtask_uids: Vec::new(),
        dependency_task_uids: Vec::new(),
        approved_requirement_ids: Vec::new(),
        phase: TaskPhase::Repairing,
        revision: 1,
        approved_plan_sha256: "b".repeat(64),
        implementation_sha256: Some(receipt.diff_hash.clone()),
        reviewed_code_head_sha: Some(receipt.head_sha.clone()),
        reviewed_code_subject_sha256: Some(receipt.subject_hash.clone()),
        code_review: Some(GateReceipt {
            receipt_uid: "00000000-0000-4000-8000-000000000007".into(),
            subject_uid: "00000000-0000-4000-8000-000000000008".into(),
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
        }),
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

    assert!(skip_recorded_failed_review_retry(&task, &receipt));
    let mut stale_success = receipt.clone();
    stale_success.verdict.pass = true;
    assert!(!skip_recorded_failed_review_retry(&task, &stale_success));
    let mut mismatched_author = receipt.clone();
    mismatched_author.author_session_id = "00000000-0000-4000-8000-000000000099".into();
    assert!(!skip_recorded_failed_review_retry(
        &task,
        &mismatched_author
    ));
    let mut wrong_gate_subject = task.clone();
    wrong_gate_subject.code_review.as_mut().unwrap().subject_uid = receipt.task_uid.clone();
    assert!(!skip_recorded_failed_review_retry(
        &wrong_gate_subject,
        &receipt
    ));
    let mut wrong_planning_item = task.clone();
    wrong_planning_item.planning_item_uid = Some("00000000-0000-4000-8000-000000000099".into());
    assert!(!skip_recorded_failed_review_retry(
        &wrong_planning_item,
        &receipt
    ));
}

#[test]
fn legacy_v1_receipts_remain_readable_but_do_not_meet_the_v2_approval_rule() {
    let mut value = receipt_for_role(crate::harness::prompt_catalog::PromptRole::CodeReviewerV1);
    value.verdict.pass = true;
    value
        .verdict
        .findings
        .push(crate::harness::prompt_catalog::ReviewFindingV1 {
            id: "finding-1".into(),
            requirement: "AC-1".into(),
            location_detail: None,
            rationale: "The reviewer reproduced the unnecessary change.".into(),
            affected_requirement_ids: vec!["AC-1".into()],
            suggested_action: Some(crate::harness::prompt_catalog::ReviewFindingActionV1::FollowUp),
            severity: crate::harness::prompt_catalog::Severity::Low,
            kind: crate::harness::prompt_catalog::FindingKind::Overengineering,
            scope: None,
            location: "src/lib.rs:1".into(),
            evidence: vec!["verified-test-report-0".into()],
            repro: None,
            proposed_correction: "Remove the single-use wrapper.".into(),
        });
    assert!(validate_receipt(&value).is_ok());
    assert!(!is_approved_verdict(&value.verdict));
    assert!(!uses_current_prompt(&value));

    let root = tempfile::tempdir().unwrap();
    crate::artifacts::atomic_write_bytes(
        &root.path().join(RECEIPT_FILE),
        &serde_json::to_vec(&value).unwrap(),
    )
    .unwrap();
    let loaded = load_receipt(root.path(), &value.task_uid).unwrap().unwrap();
    assert_eq!(
        crate::harness::prompt_catalog::validate_prompt_manifest(&loaded.prompt).unwrap(),
        crate::harness::prompt_catalog::PromptRole::CodeReviewerV1
    );
    assert_eq!(loaded.verdict.findings[0].scope, None);
}

#[test]
fn persisted_scoped_review_receipts_round_trip_and_are_bound_to_their_subject() {
    use crate::harness::prompt_catalog::PromptRole;

    for role in [PromptRole::CodeReviewerV2, PromptRole::CodeReviewer] {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join(RECEIPT_FILE);
        let value = receipt_for_role(role);
        crate::artifacts::atomic_write_bytes(&path, &serde_json::to_vec(&value).unwrap()).unwrap();

        let mut loaded = load_receipt(root.path(), &value.task_uid).unwrap().unwrap();
        assert_eq!(loaded.subject_hash, value.subject_hash);
        assert_eq!(loaded.prompt, value.prompt);
        assert!(uses_current_prompt(&loaded));
        assert!(is_approved_verdict(&loaded.verdict));

        loaded.subject_hash = "f".repeat(64);
        crate::artifacts::atomic_write_bytes(&path, &serde_json::to_vec(&loaded).unwrap()).unwrap();
        assert!(load_receipt(root.path(), &value.task_uid).is_err());
    }
}

#[test]
fn original_v4_review_receipt_still_loads_after_evidence_context_changes() {
    let root = tempfile::tempdir().unwrap();
    let value = receipt_for_role(crate::harness::prompt_catalog::PromptRole::CodeReviewer);
    let path = root.path().join(RECEIPT_FILE);
    crate::artifacts::atomic_write_bytes(&path, &serde_json::to_vec(&value).unwrap()).unwrap();

    let loaded = load_receipt(root.path(), &value.task_uid).unwrap().unwrap();
    assert_eq!(
        crate::harness::prompt_catalog::validate_prompt_manifest(&loaded.prompt).unwrap(),
        crate::harness::prompt_catalog::PromptRole::CodeReviewer
    );
    assert!(uses_current_prompt(&loaded));
}

#[test]
fn unchanged_failed_review_requires_manager_disposition_before_retry() {
    let mut failed = receipt();
    failed.subject_hash = "c".repeat(64);
    failed.verdict.subject_hash = failed.subject_hash.clone();
    failed.verdict.pass = false;

    assert!(same_code_failed_review_requires_manager_resolution(
        &failed,
        &failed.base_sha,
        &failed.head_sha,
        &failed.diff_hash,
        &failed.subject_hash,
        &failed.review_evidence_sha256,
        &[],
        false,
    ));
    assert!(
        !same_code_failed_review_requires_manager_resolution(
            &failed,
            &failed.base_sha,
            &failed.head_sha,
            &failed.diff_hash,
            &failed.subject_hash,
            &failed.review_evidence_sha256,
            &[],
            true,
        ),
        "an independently authorized contest arbitration may re-review the frozen code"
    );

    let mut repaired = failed.clone();
    repaired.head_sha = "d".repeat(40);
    assert!(!same_code_failed_review_requires_manager_resolution(
        &failed,
        &repaired.base_sha,
        &repaired.head_sha,
        &repaired.diff_hash,
        &repaired.subject_hash,
        &repaired.review_evidence_sha256,
        &[],
        false,
    ));
}

#[test]
fn review_unable_can_receive_a_fresh_independent_review_after_evidence_is_repaired() {
    let mut unable = receipt();
    unable.verdict.pass = false;
    unable.verdict.outcome = Some(crate::harness::prompt_catalog::ReviewOutcomeV1::ReviewUnable);
    unable.verdict.findings.clear();
    unable.verdict.untested = vec!["AC-1".into()];
    unable.verdict.coverage[0].status = crate::harness::prompt_catalog::CoverageStatus::Untested;

    assert!(same_code_failed_review_requires_manager_resolution(
        &unable,
        &unable.base_sha,
        &unable.head_sha,
        &unable.diff_hash,
        &unable.subject_hash,
        &unable.review_evidence_sha256,
        &[],
        false,
    ));
    assert!(same_code_failed_review_requires_manager_resolution(
        &unable,
        &unable.base_sha,
        &unable.head_sha,
        &unable.diff_hash,
        &"f".repeat(64),
        &"d".repeat(64),
        &[],
        false,
    ));
    let corrected_subject = "f".repeat(64);
    let corrected_evidence = "d".repeat(64);
    assert!(same_code_failed_review_requires_manager_resolution(
        &unable,
        &unable.base_sha,
        &unable.head_sha,
        &unable.diff_hash,
        &corrected_subject,
        &unable.review_evidence_sha256,
        &["application-verification-results-v1"],
        false,
    ));
    assert!(!same_code_failed_review_requires_manager_resolution(
        &unable,
        &unable.base_sha,
        &unable.head_sha,
        &unable.diff_hash,
        &corrected_subject,
        &corrected_evidence,
        &["application-verification-results-v1"],
        false,
    ));

    let mut legacy = unable.clone();
    legacy.review_evidence_sha256.clear();
    let history_only_subject = "b".repeat(64);
    assert_ne!(history_only_subject, legacy.subject_hash);
    assert!(same_code_failed_review_requires_manager_resolution(
        &legacy,
        &legacy.base_sha,
        &legacy.head_sha,
        &legacy.diff_hash,
        &history_only_subject,
        &corrected_evidence,
        &[],
        false,
    ));
    assert!(!same_code_failed_review_requires_manager_resolution(
        &legacy,
        &legacy.base_sha,
        &legacy.head_sha,
        &legacy.diff_hash,
        &history_only_subject,
        &corrected_evidence,
        &["application-verification-results-v1"],
        false,
    ));

    let mut finding = unable;
    finding
        .verdict
        .findings
        .push(crate::harness::prompt_catalog::ReviewFindingV1 {
            id: "F-1".into(),
            requirement: "AC-1".into(),
            severity: crate::harness::prompt_catalog::Severity::High,
            kind: crate::harness::prompt_catalog::FindingKind::Correctness,
            scope: Some(crate::harness::prompt_catalog::FindingScopeV1::Blocking),
            location: "src/lib.rs:1".into(),
            location_detail: None,
            evidence: vec!["verified-test-report-0".into()],
            repro: None,
            proposed_correction: "Fix the defect".into(),
            rationale: "Confirmed".into(),
            affected_requirement_ids: vec!["AC-1".into()],
            suggested_action: Some(crate::harness::prompt_catalog::ReviewFindingActionV1::Repair),
        });
    assert!(same_code_failed_review_requires_manager_resolution(
        &finding,
        &finding.base_sha,
        &finding.head_sha,
        &finding.diff_hash,
        &corrected_subject,
        &corrected_evidence,
        &["application-verification-results-v1"],
        false,
    ));
    finding.verdict.outcome =
        Some(crate::harness::prompt_catalog::ReviewOutcomeV1::BlockingFindings);
    assert!(same_code_failed_review_requires_manager_resolution(
        &finding,
        &finding.base_sha,
        &finding.head_sha,
        &finding.diff_hash,
        &finding.subject_hash,
        &corrected_evidence,
        &["application-verification-results-v1"],
        false,
    ));
}

#[test]
fn receipt_rejects_same_author_and_reviewer_session() {
    let mut value = receipt();
    value.reviewer_session_id = value.author_session_id.clone();
    assert!(validate_receipt(&value).is_err());

    let mut value = receipt();
    value.reviewer_run_id = value.author_run_id.clone();
    assert!(validate_receipt(&value).is_err());
}

#[test]
fn receipt_rejects_pass_with_findings_or_without_test_evidence() {
    let mut value = receipt();
    value
        .verdict
        .findings
        .push(crate::harness::prompt_catalog::ReviewFindingV1 {
            id: "finding-1".into(),
            requirement: "AC-1".into(),
            location_detail: Some(crate::harness::prompt_catalog::ReviewLocationV1 {
                file: "src/lib.rs".into(),
                line_start: Some(1),
                line_end: Some(1),
            }),
            rationale: "The required behavior is missing from the reviewed task.".into(),
            affected_requirement_ids: vec!["AC-1".into()],
            suggested_action: Some(crate::harness::prompt_catalog::ReviewFindingActionV1::FollowUp),
            severity: crate::harness::prompt_catalog::Severity::High,
            kind: crate::harness::prompt_catalog::FindingKind::Correctness,
            scope: Some(crate::harness::prompt_catalog::FindingScopeV1::Blocking),
            location: "src/lib.rs:1".into(),
            evidence: vec!["The required behavior is missing".into()],
            repro: None,
            proposed_correction: "Implement the missing behavior".into(),
        });
    assert!(validate_receipt(&value).is_err());

    let mut value = receipt();
    value.verdict.untested.push("deployment".into());
    value.verdict.coverage[0].evidence.clear();
    assert!(validate_receipt(&value).is_err());
}

#[test]
fn passing_review_may_carry_nonblocking_findings_for_manager_follow_up() {
    let mut value = receipt();
    value.affected_paths = vec!["src/lib.rs".into()];
    value.verdict.examined_files = vec!["src/lib.rs".into()];
    value
        .verdict
        .findings
        .push(crate::harness::prompt_catalog::ReviewFindingV1 {
            id: "finding-1".into(),
            requirement: "AC-1".into(),
            location_detail: Some(crate::harness::prompt_catalog::ReviewLocationV1 {
                file: "src/lib.rs".into(),
                line_start: Some(1),
                line_end: Some(1),
            }),
            rationale: "A single-use abstraction adds unnecessary indirection.".into(),
            affected_requirement_ids: vec!["AC-1".into()],
            suggested_action: Some(crate::harness::prompt_catalog::ReviewFindingActionV1::FollowUp),
            severity: crate::harness::prompt_catalog::Severity::Low,
            kind: crate::harness::prompt_catalog::FindingKind::Overengineering,
            scope: Some(crate::harness::prompt_catalog::FindingScopeV1::NonBlocking),
            location: "src/lib.rs:1".into(),
            evidence: vec!["verified-test-report-0".into()],
            repro: None,
            proposed_correction: "Move the helper into the existing module.".into(),
        });
    assert!(validate_receipt(&value).is_ok());
    assert!(is_approved_verdict(&value.verdict));
    assert!(uses_current_prompt(&value));
}
