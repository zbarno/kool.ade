use super::super::super::approved_resume::persisted_approved_gate_uid;
use super::*;
use crate::core::lifecycle::{GateActor, GateDecision, GateReceipt, TaskPhase};

#[path = "approved_resume/retry.rs"]
mod retry;

fn approved_fixture() -> (crate::core::lifecycle::TaskRecord, CodeReviewReceiptV1) {
    let mut task = qa_correction_task();
    let mut receipt = super::super::super::super::tests::receipt();
    task.planning_item_uid = Some(receipt.task_uid.clone());
    task.feature_uid = "00000000-0000-4000-8000-000000000066".into();
    receipt.feature_uid = "F-67".into();
    task.phase = TaskPhase::AwaitingRuntimeQa;
    task.implementation_sha256 = Some(receipt.diff_hash.clone());
    task.reviewed_code_head_sha = Some(receipt.head_sha.clone());
    task.reviewed_code_subject_sha256 = Some(receipt.subject_hash.clone());
    let gate_uid = uuid::Uuid::new_v5(
        &uuid::Uuid::parse_str(&task.task_uid).unwrap(),
        format!(
            "code-review-receipt:v1:{}:{}",
            receipt.subject_hash, receipt.reviewer_run_id
        )
        .as_bytes(),
    )
    .hyphenated()
    .to_string();
    let gate = GateReceipt {
        receipt_uid: gate_uid,
        subject_uid: task.task_uid.clone(),
        subject_sha256: receipt.diff_hash.clone(),
        actor: GateActor::IndependentReviewer,
        decision: GateDecision::Approved,
        recorded_at_unix_ms: 1,
        evidence_refs: receipt.evidence_ids.clone(),
        prompt_sha256: Some(receipt.prompt.identity_sha256()),
        prompt_manifest: Some(receipt.prompt.clone()),
        reviewer_run_id: Some(receipt.reviewer_run_id.clone()),
        author_run_id: Some(receipt.author_run_id.clone()),
        reviewer_session_id: Some(receipt.reviewer_session_id.clone()),
        author_session_id: Some(receipt.author_session_id.clone()),
    };
    task.code_review = Some(gate.clone());
    task.review_history = vec![gate];
    (task, receipt)
}

fn saved_author(receipt: &CodeReviewReceiptV1) -> ReviewExecutionIdentity {
    ReviewExecutionIdentity {
        execution_id: receipt.author_run_id.clone(),
        session_id: receipt.author_session_id.clone(),
        runtime_qa_screenshot_review: None,
    }
}

fn save_bound_author(
    root: &std::path::Path,
    receipt: &CodeReviewReceiptV1,
    author: &ReviewExecutionIdentity,
) {
    let report = b"approved verified report";
    std::fs::write(root.join("verified-report.json"), report).unwrap();
    persist_verified_author_identity(root, &receipt.head_sha, report, author).unwrap();
}

#[test]
fn approved_interrupted_resume_recognizes_only_the_exact_persisted_lifecycle_gate() {
    let (mut task, receipt) = approved_fixture();
    assert_eq!(
        persisted_approved_gate_uid(&task, &receipt, "F-67"),
        task.code_review
            .as_ref()
            .map(|gate| gate.receipt_uid.clone())
    );
    let subject = task.reviewed_code_subject_sha256.clone();
    task.reviewed_code_subject_sha256 = Some("9".repeat(64));
    assert!(persisted_approved_gate_uid(&task, &receipt, "F-67").is_none());
    task.reviewed_code_subject_sha256 = subject;
    assert!(persisted_approved_gate_uid(&task, &receipt, "F-68").is_none());
    let planning_uid = task.planning_item_uid.clone();
    task.planning_item_uid = Some(task.task_uid.clone());
    assert!(persisted_approved_gate_uid(&task, &receipt, "F-67").is_none());
    task.planning_item_uid = planning_uid;
    task.code_review.as_mut().unwrap().subject_uid = receipt.task_uid.clone();
    assert!(persisted_approved_gate_uid(&task, &receipt, "F-67").is_none());
}

#[test]
fn persisted_approval_matches_only_the_exact_verification_evidence_variant() {
    let (mut task, mut receipt) = approved_fixture();
    receipt
        .evidence_ids
        .push("application-verification-results-v1".into());
    receipt.review_evidence_sha256 = "e".repeat(64);
    let mut refs = receipt.evidence_ids.clone();
    refs.push(format!(
        "verification-sha256:{}",
        receipt.review_evidence_sha256
    ));
    task.code_review.as_mut().unwrap().evidence_refs = refs.clone();
    task.review_history[0].evidence_refs = refs;
    assert!(persisted_approved_gate_uid(&task, &receipt, "F-67").is_some());

    task.code_review
        .as_mut()
        .unwrap()
        .evidence_refs
        .push("untrusted-extra-evidence".into());
    assert!(persisted_approved_gate_uid(&task, &receipt, "F-67").is_none());
}

#[test]
fn approved_resume_rejects_a_matching_gate_that_is_not_latest_history() {
    let (mut task, receipt) = approved_fixture();
    let mut later = task.code_review.as_ref().unwrap().clone();
    later.receipt_uid = uuid::Uuid::new_v4().to_string();
    task.review_history.push(later);

    assert!(persisted_approved_gate_uid(&task, &receipt, "F-67").is_none());
}

#[test]
fn approved_resume_uses_saved_author_when_controller_identity_is_fresh() {
    let root = tempfile::tempdir().unwrap();
    let (task, receipt) = approved_fixture();
    let author = saved_author(&receipt);
    save_bound_author(root.path(), &receipt, &author);
    let proof_before = std::fs::read(root.path().join("verified-author-identity-v1.json")).unwrap();
    let fresh_controller = identity(10);

    let resumed = super::super::super::approved_resume::resume_approved_author_if_current(
        root.path(),
        &receipt.head_sha,
        &receipt.task_uid,
        "F-67",
        &receipt.diff_hash,
        Some(&task),
        Some(&receipt),
        None,
    )
    .unwrap()
    .unwrap();

    assert_eq!(resumed.execution_id, author.execution_id);
    assert_eq!(resumed.session_id, author.session_id);
    assert_ne!(resumed.execution_id, fresh_controller.execution_id);
    assert_eq!(
        std::fs::read(root.path().join("verified-author-identity-v1.json")).unwrap(),
        proof_before
    );
}

#[test]
fn approved_resume_rejects_tampered_saved_author_and_report() {
    let (task, receipt) = approved_fixture();
    let root = tempfile::tempdir().unwrap();
    save_bound_author(root.path(), &receipt, &identity(30));
    assert!(
        super::super::super::approved_resume::resume_approved_author_if_current(
            root.path(),
            &receipt.head_sha,
            &receipt.task_uid,
            "F-67",
            &receipt.diff_hash,
            Some(&task),
            Some(&receipt),
            None,
        )
        .is_err()
    );

    let root = tempfile::tempdir().unwrap();
    save_bound_author(root.path(), &receipt, &saved_author(&receipt));
    std::fs::write(root.path().join("verified-report.json"), b"tampered report").unwrap();
    assert!(
        super::super::super::approved_resume::resume_approved_author_if_current(
            root.path(),
            &receipt.head_sha,
            &receipt.task_uid,
            "F-67",
            &receipt.diff_hash,
            Some(&task),
            Some(&receipt),
            None,
        )
        .is_err()
    );
}

#[test]
fn approved_resume_rejects_receipt_that_no_longer_matches_lifecycle_gate() {
    let root = tempfile::tempdir().unwrap();
    let (task, mut receipt) = approved_fixture();
    save_bound_author(root.path(), &receipt, &saved_author(&receipt));
    receipt.author_run_id = identity(30).execution_id;
    assert!(
        super::super::super::approved_resume::resume_approved_author_if_current(
            root.path(),
            &receipt.head_sha,
            &receipt.task_uid,
            "F-67",
            &receipt.diff_hash,
            Some(&task),
            Some(&receipt),
            None,
        )
        .is_err()
    );
}

#[test]
fn persisted_runtime_qa_approval_never_falls_back_without_exact_receipt() {
    let root = tempfile::tempdir().unwrap();
    let (task, receipt) = approved_fixture();
    save_bound_author(root.path(), &receipt, &saved_author(&receipt));
    let mut wrong_receipt = super::super::super::super::tests::receipt();
    wrong_receipt.task_uid = receipt.task_uid.clone();
    wrong_receipt.head_sha = "9".repeat(40);
    for prior in [None, Some(&wrong_receipt)] {
        assert!(
            super::super::super::approved_resume::resume_approved_author_if_current(
                root.path(),
                &receipt.head_sha,
                &receipt.task_uid,
                "F-67",
                &receipt.diff_hash,
                Some(&task),
                prior,
                None,
            )
            .is_err()
        );
    }
}

#[test]
fn approved_receipt_recovers_author_before_lifecycle_gate_persistence() {
    let root = tempfile::tempdir().unwrap();
    let (mut task, receipt) = approved_fixture();
    task.phase = TaskPhase::AwaitingReview;
    task.code_review = None;
    task.review_history.clear();
    task.reviewed_code_subject_sha256 = None;
    task.reviewed_code_head_sha = None;
    save_bound_author(root.path(), &receipt, &saved_author(&receipt));

    let resumed = super::super::super::approved_resume::resume_approved_author_if_current(
        root.path(),
        &receipt.head_sha,
        &receipt.task_uid,
        "F-67",
        &receipt.diff_hash,
        Some(&task),
        Some(&receipt),
        None,
    )
    .unwrap()
    .unwrap();

    assert_eq!(resumed.execution_id, receipt.author_run_id);
    assert_eq!(resumed.session_id, receipt.author_session_id);
}
