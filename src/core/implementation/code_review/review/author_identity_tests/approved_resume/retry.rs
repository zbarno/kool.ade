use super::*;

#[test]
fn approved_retry_receipt_recovers_author_before_lifecycle_persistence_only_with_exact_proof() {
    let root = tempfile::tempdir().unwrap();
    let (mut task, mut receipt) = approved_fixture();
    task.phase = TaskPhase::Repairing;
    task.code_review.as_mut().unwrap().decision = GateDecision::ChangesRequested;
    let prior_gate = task.code_review.as_ref().unwrap().clone();
    task.reviewed_code_subject_sha256 = Some(receipt.subject_hash.clone());
    task.review_history = vec![prior_gate.clone()];

    let proof = crate::core::implementation::code_review::ReviewUnableRetryProof {
        prior_receipt_sha256: "d".repeat(64),
        prior_lifecycle_receipt_uid: prior_gate.receipt_uid.clone(),
        prior_subject_sha256: receipt.subject_hash.clone(),
        head_sha: receipt.head_sha.clone(),
        diff_sha256: receipt.diff_hash.clone(),
        author_run_id: receipt.author_run_id.clone(),
        author_session_id: receipt.author_session_id.clone(),
        reviewer_run_id: receipt.reviewer_run_id.clone(),
        reviewer_session_id: receipt.reviewer_session_id.clone(),
        prior_findings_count: 0,
        verification_sha256: "f".repeat(64),
    };
    receipt.subject_hash = "9".repeat(64);
    receipt.verdict.subject_hash = receipt.subject_hash.clone();
    receipt.reviewer_run_id = "00000000-0000-4000-8000-000000000012".into();
    receipt.reviewer_session_id = "00000000-0000-4000-8000-000000000013".into();
    receipt.review_evidence_sha256 = proof.verification_sha256.clone();
    receipt
        .evidence_ids
        .push("application-verification-results-v1".into());
    save_bound_author(root.path(), &receipt, &saved_author(&receipt));

    assert_eq!(
        super::super::super::attempts::existing_review_attempt_ids(
            Some(&task),
            Some(&receipt),
            "F-67",
            Some(&proof),
        ),
        Vec::<String>::new()
    );
    assert_eq!(
        super::super::super::attempts::existing_review_attempt_ids(
            Some(&task),
            Some(&receipt),
            "F-67",
            None,
        ),
        vec![prior_gate.receipt_uid.clone()]
    );

    let resumed = super::super::super::approved_resume::resume_approved_author_if_current(
        root.path(),
        &receipt.head_sha,
        &receipt.task_uid,
        "F-67",
        &receipt.diff_hash,
        Some(&task),
        Some(&receipt),
        Some(&proof),
    )
    .unwrap()
    .unwrap();
    assert_eq!(resumed.execution_id, receipt.author_run_id);
    assert_eq!(resumed.session_id, receipt.author_session_id);

    let mut tampered_proof = proof;
    tampered_proof.prior_lifecycle_receipt_uid = uuid::Uuid::new_v4().to_string();
    assert!(
        super::super::super::approved_resume::resume_approved_author_if_current(
            root.path(),
            &receipt.head_sha,
            &receipt.task_uid,
            "F-67",
            &receipt.diff_hash,
            Some(&task),
            Some(&receipt),
            Some(&tampered_proof),
        )
        .is_err()
    );
}
