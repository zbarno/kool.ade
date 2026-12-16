use super::*;

#[test]
fn legacy_functional_evidence_absence_matches_only_unchecked_legacy_shape() {
    let mut old_serialized = serde_json::to_value(evidence()).unwrap();
    old_serialized
        .as_object_mut()
        .unwrap()
        .remove("functional_test_evidence_checked");
    let legacy: QaScenarioSourceEvidenceV1 = serde_json::from_value(old_serialized).unwrap();
    let receipt_evidence = crate::runtime_qa::QaFunctionalTestEvidenceV1 {
        task_uid: "task".into(),
        complete_diff_hash: "b".repeat(64),
        review_subject_sha256: "c".repeat(64),
        receipt: passing_receipt(),
        approved_dependency_ids: vec![],
        execution_id: "execution".into(),
        approved_recipe_argv_sha256: "d".repeat(64),
        named_results: vec!["test unit::accepts ... ok".into()],
    };
    let current = evidence()
        .with_functional_test_evidence(&"a".repeat(40), &[receipt_evidence])
        .unwrap();
    assert!(current.matches_legacy_without_functional_evidence(&legacy));

    let checked_empty = evidence()
        .with_functional_test_evidence(&"a".repeat(40), &[])
        .unwrap();
    assert!(!current.matches_legacy_without_functional_evidence(&checked_empty));
}

#[test]
fn functional_evidence_is_compact_head_bound_and_integrity_protected() {
    let mut evidence = evidence();
    let receipt = passing_receipt();
    let item = crate::runtime_qa::QaFunctionalTestEvidenceV1 {
        task_uid: "task".into(),
        complete_diff_hash: "b".repeat(64),
        review_subject_sha256: "c".repeat(64),
        receipt,
        approved_dependency_ids: vec![],
        execution_id: "execution".into(),
        approved_recipe_argv_sha256: "d".repeat(64),
        named_results: vec!["test unit::accepts ... ok".into()],
    };
    evidence = evidence
        .with_functional_test_evidence(&"a".repeat(40), std::slice::from_ref(&item))
        .unwrap();
    evidence.validate_integrity().unwrap();
    assert_eq!(
        evidence.functional_test_evidence.as_ref().unwrap().tests[0].name,
        "unit::accepts"
    );
    let disclosure = evidence
        .functional_test_evidence
        .as_ref()
        .unwrap()
        .disclosure();
    assert!(disclosure.contains("unit::accepts"));
    assert!(
        disclosure.contains(
            &evidence
                .functional_test_evidence
                .as_ref()
                .unwrap()
                .receipt_sha256s[0]
        )
    );
    assert!(disclosure.contains("Test names alone do not establish coverage"));
    let mut unsafe_name = evidence.clone();
    unsafe_name.functional_test_evidence.as_mut().unwrap().tests[0].name = "unsafe/name".into();
    assert!(unsafe_name.reseal().is_err());
    let mut unbound_receipt = evidence.clone();
    unbound_receipt
        .functional_test_evidence
        .as_mut()
        .unwrap()
        .tests[0]
        .receipt_sha256 = "e".repeat(64);
    assert!(unbound_receipt.reseal().is_err());
    let mut invalid_recipe_hash = evidence.clone();
    invalid_recipe_hash
        .functional_test_evidence
        .as_mut()
        .unwrap()
        .tests[0]
        .recipe_argv_sha256 = "not-a-hash".into();
    assert!(invalid_recipe_hash.reseal().is_err());
    let mut changed = evidence.clone();
    changed.functional_test_evidence.as_mut().unwrap().tests[0]
        .name
        .push_str("_changed");
    assert!(changed.validate_integrity().is_err());
    assert!(
        evidence
            .with_functional_test_evidence(&"e".repeat(40), &[item])
            .is_err()
    );
}

#[test]
fn functional_evidence_rejects_unsafe_names_and_oversized_payloads() {
    let evidence = evidence();
    let mut item = crate::runtime_qa::QaFunctionalTestEvidenceV1 {
        task_uid: "task".into(),
        complete_diff_hash: "b".repeat(64),
        review_subject_sha256: "c".repeat(64),
        receipt: passing_receipt(),
        approved_dependency_ids: vec![],
        execution_id: "execution".into(),
        approved_recipe_argv_sha256: "d".repeat(64),
        named_results: vec!["test secret/path ... ok".into()],
    };
    let omitted = evidence
        .clone()
        .with_functional_test_evidence(&"a".repeat(40), std::slice::from_ref(&item))
        .unwrap();
    assert!(omitted.functional_test_evidence.as_ref().unwrap().truncated);
    assert!(
        omitted
            .functional_test_evidence
            .as_ref()
            .unwrap()
            .tests
            .is_empty()
    );
    item.named_results = (0..100)
        .map(|_| format!("test {} ... ok", "x".repeat(256)))
        .collect();
    let bounded = evidence
        .with_functional_test_evidence(&"a".repeat(40), &[item])
        .unwrap();
    assert!(bounded.functional_test_evidence.as_ref().unwrap().truncated);
    bounded.validate_integrity().unwrap();
}

#[test]
fn functional_evidence_aggregates_receipts_before_truncating_within_byte_bound() {
    let evidence = evidence();
    let mut item = crate::runtime_qa::QaFunctionalTestEvidenceV1 {
        task_uid: "task".into(),
        complete_diff_hash: "b".repeat(64),
        review_subject_sha256: "c".repeat(64),
        receipt: passing_receipt(),
        approved_dependency_ids: vec![],
        execution_id: "execution".into(),
        approved_recipe_argv_sha256: "d".repeat(64),
        named_results: vec!["test unit::accepts ... ok".into()],
    };
    let receipts = (1..=129)
        .map(|id| {
            item.receipt.receipt_id = uuid::Uuid::from_u128(id).to_string();
            item.clone()
        })
        .collect::<Vec<_>>();
    let bounded = evidence
        .with_functional_test_evidence(&"a".repeat(40), &receipts)
        .unwrap();
    let compact = bounded.functional_test_evidence.as_ref().unwrap();
    assert_eq!(compact.passing_receipt_count, 129);
    assert_eq!(compact.receipt_sha256s.len(), 128);
    assert!(compact.receipt_hashes_truncated);
    assert!(compact.truncated);
    assert!(serde_json::to_vec(compact).unwrap().len() <= 24 * 1024);
    bounded.validate_integrity().unwrap();
}

#[test]
fn functional_evidence_counts_toward_exact_total_source_byte_bound() {
    let item = crate::runtime_qa::QaFunctionalTestEvidenceV1 {
        task_uid: "task".into(),
        complete_diff_hash: "b".repeat(64),
        review_subject_sha256: "c".repeat(64),
        receipt: passing_receipt(),
        approved_dependency_ids: vec![],
        execution_id: "execution".into(),
        approved_recipe_argv_sha256: "d".repeat(64),
        named_results: vec!["test unit::accepts ... ok".into()],
    };
    let compact = evidence()
        .with_functional_test_evidence(&"a".repeat(40), &[item])
        .unwrap()
        .functional_test_evidence
        .unwrap();
    let functional_bytes = serde_json::to_vec(&compact).unwrap().len();
    let artifact_total = super::MAX_TOTAL_BYTES - functional_bytes + 1;
    let artifact_size = super::MAX_ARTIFACT_BYTES;
    let mut artifacts = Vec::new();
    let mut remaining = artifact_total;
    while remaining > 0 {
        let size = remaining.min(artifact_size);
        let content = "x".repeat(size);
        let index = artifacts.len();
        artifacts.push(QaScenarioArtifactEvidenceV1 {
            path: format!("artifact-{index:02}.txt"),
            sha256: digest(content.as_bytes()),
            content,
        });
        remaining -= size;
    }
    let mut source = QaScenarioSourceEvidenceV1::seal(artifacts).unwrap();
    source.functional_test_evidence = Some(compact);
    source.functional_test_evidence_checked = true;
    let error = source.reseal().unwrap_err();
    assert!(error.contains("scenario synthesis evidence exceeds its total byte bound"));
}

fn passing_receipt() -> crate::project_runtime::RuntimeReceiptV1 {
    crate::project_runtime::RuntimeReceiptV1 {
        schema_version: 1,
        receipt_id: "00000000-0000-4000-8000-000000000001".into(),
        operation: crate::project_runtime::RuntimeOperation::Test,
        task_id: "00000000-0000-4000-8000-000000000002".into(),
        target_id: "00000000-0000-4000-8000-000000000003".into(),
        source_sha: "a".repeat(40),
        recipe_id: None,
        state: crate::project_runtime::RuntimeReceiptState::Passed,
        exit_code: Some(0),
        artifact_hashes: Default::default(),
        prepared_dependency_ids: vec![],
        log_reference: None,
        observed_at_unix_ms: 1,
    }
}
