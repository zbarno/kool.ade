use super::*;

fn repair_context() -> crate::core::implementation::ManagerRepairContextV1 {
    crate::core::implementation::ManagerRepairContextV1 {
        work_id: "00000000-0000-4000-8000-000000000001".into(),
        task_uid: "00000000-0000-4000-8000-000000000002".into(),
        finding_id: "finding-1".into(),
        finding_fingerprint: Some("a".repeat(64)),
        reviewed_subject_hash: "b".repeat(64),
        reviewed_head_sha: "c".repeat(40),
        evidence_ref: "code-review-finding:0123456789abcdef01234567".into(),
        manager_reason: "Repair this blocking review finding.".into(),
        finding_record: "Blocking finding in src/lib.rs".into(),
        reviewed_receipt_binding: Some("d".repeat(64)),
        code_review_findings: vec![
            crate::core::implementation::ManagerCodeReviewRepairFindingV1 {
                work_id: "00000000-0000-4000-8000-000000000009".into(),
                finding_id: "finding-2".into(),
                finding_fingerprint: "e".repeat(64),
                evidence_ref: "code-review-finding:abcdef0123456789abcdef01".into(),
                manager_reason: "Repair this second blocking review finding.".into(),
                finding_record: "Second blocking finding in src/worker.rs".into(),
            },
        ],
    }
}

#[test]
fn recovery_binding_changes_for_repair_assignment_and_stays_stable_on_resume() {
    let repair = repair_context();
    let resumed_repair = repair.clone();
    let mut before_repair = serde_json::json!({"ticket": "task.md"});
    let mut assigned_repair = before_repair.clone();
    let mut resumed = before_repair.clone();

    add_repair_context_identity(&mut before_repair, None).unwrap();
    add_repair_context_identity(&mut assigned_repair, Some(&repair)).unwrap();
    add_repair_context_identity(&mut resumed, Some(&resumed_repair)).unwrap();

    assert_eq!(before_repair, serde_json::json!({"ticket": "task.md"}));
    assert_ne!(before_repair, assigned_repair);
    assert_eq!(assigned_repair, resumed);
    assert_eq!(
        assigned_repair["manager_repair_context_sha256"],
        serde_json::json!(digest(&serde_json::to_vec(&repair).unwrap()))
    );
}

#[test]
fn empty_batch_preserves_the_legacy_repair_context_sha256_input() {
    const LEGACY_JSON: &[u8] = br#"{"workId":"00000000-0000-4000-8000-000000000001","taskUid":"00000000-0000-4000-8000-000000000002","findingId":"finding-1","findingFingerprint":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","reviewedSubjectHash":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","reviewedHeadSha":"cccccccccccccccccccccccccccccccccccccccc","evidenceRef":"code-review-finding:0123456789abcdef01234567","managerReason":"Repair this blocking review finding.","findingRecord":"Blocking finding in src/lib.rs"}"#;
    let legacy: crate::core::implementation::ManagerRepairContextV1 =
        serde_json::from_slice(LEGACY_JSON).unwrap();
    assert_eq!(legacy.reviewed_receipt_binding, None);
    assert!(legacy.code_review_findings.is_empty());
    assert_eq!(serde_json::to_vec(&legacy).unwrap(), LEGACY_JSON);
    assert_eq!(
        digest(&serde_json::to_vec(&legacy).unwrap()),
        digest(LEGACY_JSON)
    );
}

#[test]
fn recovery_binding_fingerprint_changes_when_repair_identity_changes() {
    let repair = repair_context();
    let mut changed = repair.clone();
    changed.manager_reason.push_str(" Refined scope.");
    let mut first = serde_json::json!({});
    let mut second = serde_json::json!({});

    add_repair_context_identity(&mut first, Some(&repair)).unwrap();
    add_repair_context_identity(&mut second, Some(&changed)).unwrap();

    assert_ne!(first, second);

    let mut changed_sibling = repair.clone();
    changed_sibling.code_review_findings[0]
        .finding_record
        .push_str(" changed");
    let mut third = serde_json::json!({});
    add_repair_context_identity(&mut third, Some(&changed_sibling)).unwrap();
    assert_ne!(first, third);
}
