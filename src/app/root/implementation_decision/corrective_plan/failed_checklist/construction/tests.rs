mod passed_fixed_test;

use super::{
    exact_bindings, exact_evidence_pairs_match, revised_instruction_set, same_unique_ids,
    unique_binding_finding_ids,
};

fn prior_plan() -> crate::core::lifecycle::CorrectivePlanV1 {
    let grant = crate::core::lifecycle::ConsolidatedRepairAuthorizationV1 {
        task_uid: "task".into(),
        approved_plan_sha256: "a".repeat(64),
        source_message_id: "message".into(),
        source_context_sha256: "b".repeat(64),
        direction_decision_uid: "00000000-0000-4000-8000-000000000010".into(),
        direction_revision: 1,
        direction_created_at_unix_ms: 1,
        direction_sha256: "c".repeat(64),
        review_receipt_uid: "00000000-0000-4000-8000-000000000011".into(),
        review_subject_sha256: "d".repeat(64),
        review_diff_sha256: "e".repeat(64),
        reviewed_head_sha: "f".repeat(40),
        blocking_finding_ids: vec!["finding-1".into()],
        authorized_at_revision: 1,
        consumed: true,
        prior_review_bindings: Vec::new(),
        corrective_plan: None,
    };
    crate::core::lifecycle::CorrectivePlanV1 {
        decision_uid: "00000000-0000-4000-8000-000000000001".into(),
        source_message_id: "message".into(),
        source_context_sha256: "b".repeat(64),
        direction_sha256: "c".repeat(64),
        task_spec_sha256: "d".repeat(64),
        approved_plan_sha256: "e".repeat(64),
        rejected_head_sha: "1".repeat(40),
        rejected_diff_sha256: "2".repeat(64),
        rejected_subject_sha256: "3".repeat(64),
        rejected_receipt_uid: "00000000-0000-4000-8000-000000000012".into(),
        blocking_finding_ids: vec!["finding-1".into()],
        prior_review_bindings: Vec::new(),
        prior_grant: grant,
        items: vec![
            crate::core::lifecycle::CorrectivePlanItemV1 {
                item_uid: "00000000-0000-4000-8000-000000000020".into(),
                instruction: "require-new-rust-tests Original instruction for the failed item"
                    .into(),
            },
            crate::core::lifecycle::CorrectivePlanItemV1 {
                item_uid: "00000000-0000-4000-8000-000000000021".into(),
                instruction: "Second requirement".into(),
            },
        ],
        failed_checklist: None,
    }
}

fn view() -> crate::ui::task_detail::FailedChecklistView {
    let plan = prior_plan();
    crate::ui::task_detail::FailedChecklistView {
        prior_decision_uid: plan.decision_uid,
        review_sha256: "a".repeat(64),
        evidence_correction: false,
        alias_proofs: Vec::new(),
        items: vec![
            crate::ui::task_detail::FailedChecklistItemView {
                prior_item_uid: plan.items[0].item_uid.clone(),
                instruction: plan.items[0].instruction.clone(),
                finding_ids: vec!["finding-b".into(), "finding-a".into()],
            },
            crate::ui::task_detail::FailedChecklistItemView {
                prior_item_uid: plan.items[1].item_uid.clone(),
                instruction: plan.items[1].instruction.clone(),
                finding_ids: vec!["finding-c".into()],
            },
        ],
    }
}

#[test]
fn failed_checklist_bindings_are_sorted_by_item_then_finding() {
    let pairs = exact_bindings(&view(), &prior_plan()).unwrap();
    assert_eq!(pairs[0].finding_id, "finding-a");
    assert_eq!(pairs[1].finding_id, "finding-b");
    assert_eq!(pairs[2].prior_item_index, 1);
}

#[test]
fn one_finding_can_cover_multiple_items_without_weakening_blocker_checks() {
    let mut view = view();
    view.items[0].finding_ids = vec!["A".into()];
    view.items[1].finding_ids = vec!["B".into(), "A".into()];
    let bindings = exact_bindings(&view, &prior_plan()).unwrap();
    let evidence = vec![
        ("A".into(), view.items[0].prior_item_uid.clone()),
        ("B".into(), view.items[1].prior_item_uid.clone()),
        ("A".into(), view.items[1].prior_item_uid.clone()),
    ];

    assert_eq!(bindings.len(), 3);
    assert!(exact_evidence_pairs_match(&evidence, &bindings));
    let finding_ids = unique_binding_finding_ids(&bindings);
    assert_eq!(finding_ids, vec!["A".to_owned(), "B".to_owned()]);
    assert!(same_unique_ids(&["B".into(), "A".into()], &finding_ids));
    assert!(!same_unique_ids(
        &["A".into(), "A".into(), "B".into()],
        &finding_ids
    ));

    let mut duplicate_pair = view.clone();
    duplicate_pair.items[1].finding_ids.push("A".into());
    assert!(exact_bindings(&duplicate_pair, &prior_plan()).is_err());

    let missing_pair = &evidence[..2];
    assert!(!exact_evidence_pairs_match(missing_pair, &bindings));
    let mut duplicate_evidence = evidence.clone();
    duplicate_evidence.push(evidence[0].clone());
    assert!(!exact_evidence_pairs_match(&duplicate_evidence, &bindings));
}

#[test]
fn malformed_failed_checklist_bindings_fail_closed() {
    let mut invalid = view();
    invalid.items[1].prior_item_uid = invalid.items[0].prior_item_uid.clone();
    assert!(exact_bindings(&invalid, &prior_plan()).is_err());
    let mut invalid = view();
    invalid.items[0].finding_ids.push("finding-a".into());
    assert!(exact_bindings(&invalid, &prior_plan()).is_err());
}

#[test]
fn finding_id_comparison_ignores_order_and_rejects_duplicates() {
    assert!(super::same_unique_ids(
        &["finding-b".into(), "finding-a".into()],
        &["finding-a".into(), "finding-b".into()],
    ));
    assert!(!super::same_unique_ids(
        &["finding-a".into(), "finding-a".into()],
        &["finding-a".into()],
    ));
    assert!(!super::same_unique_ids(
        &["finding-a".into()],
        &["finding-a".into(), "finding-a".into()],
    ));
}

#[test]
fn evidence_correction_contract_preserves_passed_items_and_rejects_incomplete_replacements() {
    let mut original = prior_plan();
    original.items[1]
        .instruction
        .push_str(" require-source-change=src/one.rs require-new-rust-test=prior_one");
    original
        .items
        .push(crate::core::lifecycle::CorrectivePlanItemV1 {
            item_uid: "00000000-0000-4000-8000-000000000022".into(),
            instruction:
                "Third requirement require-source-change=src/two.rs require-new-rust-test=prior_two"
                    .into(),
        });
    let mut active = original.clone();
    active.failed_checklist = Some(Box::new(
        crate::core::lifecycle::FailedChecklistRemediationV1 {
            prior_plan: Box::new(original.clone()),
            prior_decision_uid: original.decision_uid.clone(),
            rejected_receipt_uid: "receipt".into(),
            rejected_head_sha: "4".repeat(40),
            rejected_diff_sha256: "5".repeat(64),
            rejected_subject_sha256: "6".repeat(64),
            blocking_finding_ids: vec!["finding-1".into()],
            review_receipt_sha256: "7".repeat(64),
            revised_decision_uid: "00000000-0000-4000-8000-000000000030".into(),
            revised_direction_text: "synthetic revised direction".into(),
            prior_item_uids: original
                .items
                .iter()
                .map(|item| item.item_uid.clone())
                .collect(),
            failed_item_indexes: vec![1, 2],
            bindings: Vec::new(),
        },
    ));
    let mut binding = view();
    binding.evidence_correction = true;
    binding.alias_proofs = vec![crate::ui::task_detail::FailedChecklistAliasProofView {
        item_index: 1,
        item_uid: active.items[1].item_uid.clone(),
        changed_path: "src/example.rs".into(),
        test_name: "test_direct_alias".into(),
        source_blob_sha256: "8".repeat(64),
    }];
    binding.items[0].finding_ids.clear();
    binding.items[1].instruction = original.items[1].instruction.clone();
    binding
        .items
        .push(crate::ui::task_detail::FailedChecklistItemView {
            prior_item_uid: original.items[2].item_uid.clone(),
            instruction: original.items[2].instruction.clone(),
            finding_ids: vec!["finding-d".into()],
        });
    let first = "Handle the first finding. require-source-change=src/one.rs require-new-rust-test=fresh_one require-test-calls=handle_first,assert_first";
    let second = "Handle the second finding. require-source-change=src/two.rs require-new-rust-test=fresh_two require-test-calls=handle_second,assert_second";
    let instructions = vec![
        original.items[0].instruction.clone(),
        first.into(),
        second.into(),
    ];

    super::validate_evidence_correction_contract(&binding, &active, &instructions).unwrap();
    let mut changed_passed_item = instructions.clone();
    changed_passed_item[0].push_str(" altered");
    assert!(
        super::validate_evidence_correction_contract(&binding, &active, &changed_passed_item)
            .is_err()
    );
    let missing_marker = vec![
        original.items[0].instruction.clone(),
        first.into(),
        "Handle it require-source-change=src/two.rs require-new-rust-test=fresh_two".into(),
    ];
    assert!(
        super::validate_evidence_correction_contract(&binding, &active, &missing_marker).is_err()
    );
    let unrelated_source = vec![
        original.items[0].instruction.clone(),
        first.replace("src/one.rs", "src/other.rs"),
        second.into(),
    ];
    assert!(
        super::validate_evidence_correction_contract(&binding, &active, &unrelated_source).is_err()
    );
    let swapped_sources = vec![
        original.items[0].instruction.clone(),
        first.replace("src/one.rs", "src/two.rs"),
        second.replace("src/two.rs", "src/one.rs"),
    ];
    assert!(
        super::validate_evidence_correction_contract(&binding, &active, &swapped_sources).is_err()
    );
    let reused_test = vec![
        original.items[0].instruction.clone(),
        first.replace("fresh_one", "prior_one"),
        second.into(),
    ];
    assert!(super::validate_evidence_correction_contract(&binding, &active, &reused_test).is_err());
}

#[test]
fn evidence_correction_requires_the_exact_trusted_alias_proof() {
    let mut view = view();
    view.evidence_correction = true;
    view.alias_proofs = vec![crate::ui::task_detail::FailedChecklistAliasProofView {
        item_index: 0,
        item_uid: view.items[0].prior_item_uid.clone(),
        changed_path: "src/example.rs".into(),
        test_name: "test_direct_alias".into(),
        source_blob_sha256: "a".repeat(64),
    }];
    let proof = crate::core::implementation::FailedChecklistAliasProof {
        item_index: 0,
        item_uid: view.items[0].prior_item_uid.clone(),
        changed_path: "src/example.rs".into(),
        test_name: "test_direct_alias".into(),
        source_blob_sha256: "a".repeat(64),
    };

    assert!(super::exact_alias_proofs_match(
        &view,
        std::slice::from_ref(&proof)
    ));
    let mut altered = view.clone();
    altered.alias_proofs[0].source_blob_sha256 = "b".repeat(64);
    assert!(!super::exact_alias_proofs_match(
        &altered,
        std::slice::from_ref(&proof)
    ));
    assert!(!super::exact_alias_proofs_match(&view, &[]));
}

#[test]
fn revised_raw_direction_preserves_the_existing_required_marker_in_item_one() {
    let original = [
        "require-new-rust-tests Original instruction for the failed item".into(),
        "Preserve the second instruction".into(),
    ];
    let revised = revised_instruction_set(&original).unwrap();
    assert_eq!(revised, original);

    let raw_direction = super::super::super::decision_text(&revised);
    let parsed = crate::core::lifecycle::CorrectivePlanItemV1::parse_direction(
        "00000000-0000-4000-8000-000000000001",
        &raw_direction,
    )
    .unwrap();
    assert_eq!(parsed[0].instruction, original[0]);
    assert_eq!(parsed[1].instruction, original[1]);
    assert!(raw_direction.starts_with(
        "repair-checklist item-1 require-new-rust-tests Original instruction for the failed item"
    ));
}

#[test]
fn revised_raw_direction_rejects_missing_or_duplicate_required_markers() {
    assert!(
        revised_instruction_set(&[
            "Original instruction without the required marker".into(),
            "Preserve the second instruction".into(),
        ])
        .is_err()
    );
    assert!(
        revised_instruction_set(&[
            "require-new-rust-tests Original instruction".into(),
            "Preserve require-new-rust-tests in the second instruction".into()
        ])
        .is_err()
    );
}
