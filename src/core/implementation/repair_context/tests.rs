use super::*;

fn valid_context() -> ManagerRepairContextV1 {
    ManagerRepairContextV1 {
        work_id: "00000000-0000-4000-8000-000000000001".into(),
        task_uid: "00000000-0000-4000-8000-000000000002".into(),
        finding_id: "finding-17".into(),
        finding_fingerprint: Some("c".repeat(64)),
        reviewed_subject_hash: "a".repeat(64),
        reviewed_head_sha: "b".repeat(40),
        evidence_ref: "code-review-finding:0123456789abcdef01234567".into(),
        manager_reason: "The finding identifies a concrete missing acceptance criterion.".into(),
        finding_record: "Blocking correctness issue in src/lib.rs".into(),
        reviewed_receipt_binding: None,
        code_review_findings: Vec::new(),
    }
}

#[test]
fn manager_repair_context_accepts_bounded_exact_task_evidence() {
    assert!(valid_context().validate().is_ok());
}

#[test]
fn legacy_repair_context_serialization_and_deserialization_stay_compatible() {
    const LEGACY_JSON: &str = r#"{"workId":"00000000-0000-4000-8000-000000000001","taskUid":"00000000-0000-4000-8000-000000000002","findingId":"finding-17","findingFingerprint":"cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc","reviewedSubjectHash":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","reviewedHeadSha":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","evidenceRef":"code-review-finding:0123456789abcdef01234567","managerReason":"The finding identifies a concrete missing acceptance criterion.","findingRecord":"Blocking correctness issue in src/lib.rs"}"#;
    let bytes = serde_json::to_vec(&valid_context()).unwrap();
    assert_eq!(bytes, LEGACY_JSON.as_bytes());
    let serialized: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert!(serialized.get("reviewedReceiptBinding").is_none());
    assert!(serialized.get("codeReviewFindings").is_none());
    let restored: ManagerRepairContextV1 = serde_json::from_value(serialized).unwrap();
    assert!(restored.reviewed_receipt_binding.is_none());
    assert!(restored.code_review_findings.is_empty());
}

#[test]
fn manager_repair_context_rejects_invalid_identity_and_unbounded_evidence() {
    let mut invalid = valid_context();
    invalid.task_uid = "task-1".into();
    assert!(invalid.validate().is_err());

    let mut invalid = valid_context();
    invalid.reviewed_head_sha = "not-a-commit".into();
    assert!(invalid.validate().is_err());

    let mut invalid = valid_context();
    invalid.evidence_ref = "code-review-finding:not-hexadecimal-00000000".into();
    assert!(invalid.validate().is_err());

    let mut invalid = valid_context();
    invalid.finding_record = "x".repeat(8193);
    assert!(invalid.validate().is_err());
}

#[test]
fn batched_code_review_context_preserves_each_identity_and_rejects_bad_siblings() {
    use crate::core::implementation::ManagerCodeReviewRepairFindingV1;
    let sibling = ManagerCodeReviewRepairFindingV1 {
        work_id: "00000000-0000-4000-8000-000000000009".into(),
        finding_id: "finding-18".into(),
        finding_fingerprint: "d".repeat(64),
        evidence_ref: "code-review-finding:abcdef0123456789abcdef01".into(),
        manager_reason: "This sibling blocks the same approved task scope.".into(),
        finding_record: "A distinct validated reviewer finding.".into(),
    };
    let context = ManagerRepairContextV1 {
        code_review_findings: vec![sibling.clone()],
        reviewed_receipt_binding: Some("f".repeat(64)),
        ..valid_context()
    };
    assert!(context.validate().is_ok());
    let mut stale = context.clone();
    stale.code_review_findings[0].finding_fingerprint = "invalid".into();
    assert!(stale.validate().is_err());
    let mut mismatched_evidence = context;
    mismatched_evidence.code_review_findings[0].evidence_ref = "untrusted-summary".into();
    assert!(mismatched_evidence.validate().is_err());
}

#[test]
fn manager_repair_context_accepts_persisted_runtime_qa_identity() {
    let finding_id = "00000000-0000-4000-8000-000000000003";
    let context = ManagerRepairContextV1 {
        finding_id: finding_id.into(),
        evidence_ref: format!("runtime-qa-finding:{finding_id}"),
        finding_fingerprint: None,
        finding_record: r#"{"smallest_fix":"restore expected behavior"}"#.into(),
        code_review_findings: Vec::new(),
        ..valid_context()
    };
    assert!(context.is_runtime_qa());
    assert!(context.validate().is_ok());

    let invalid = ManagerRepairContextV1 {
        evidence_ref: "runtime-qa-finding:not-a-uuid".into(),
        ..context
    };
    assert!(invalid.validate().is_err());
}
