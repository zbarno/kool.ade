use super::{prior_plan, view};

#[test]
fn evidence_correction_contract_rejects_passed_fixed_test_obligations() {
    let mut original = prior_plan();
    original.items[0]
        .instruction
        .push_str(" require-new-rust-test=prior_passed_test");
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
            failed_item_indexes: vec![1],
            bindings: vec![crate::core::lifecycle::FailedChecklistFindingBindingV1 {
                finding_id: "finding-1".into(),
                prior_item_index: 1,
                prior_item_uid: original.items[1].item_uid.clone(),
            }],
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
    binding.items[0].instruction = original.items[0].instruction.clone();
    binding.items[0].finding_ids.clear();
    binding.items[1].instruction = original.items[1].instruction.clone();
    binding.items[1].finding_ids = vec!["finding-1".into()];
    let instructions = vec![
        original.items[0].instruction.clone(),
        "Handle it require-source-change=src/one.rs require-new-rust-test=fresh_test require-test-calls=handle_it,assert_it".into(),
    ];

    let baseline_original = prior_plan();
    let mut baseline_active = active.clone();
    baseline_active.items = baseline_original.items.clone();
    *baseline_active
        .failed_checklist
        .as_mut()
        .unwrap()
        .prior_plan = baseline_original.clone();
    let mut baseline_binding = binding.clone();
    baseline_binding.items[0].instruction = baseline_original.items[0].instruction.clone();
    let baseline_instructions = vec![
        baseline_original.items[0].instruction.clone(),
        instructions[1].clone(),
    ];
    super::super::validate_evidence_correction_contract(
        &baseline_binding,
        &baseline_active,
        &baseline_instructions,
    )
    .unwrap();

    let error =
        super::super::validate_evidence_correction_contract(&binding, &active, &instructions)
            .unwrap_err();
    assert_eq!(
        error.to_string(),
        "Evidence correction cannot preserve a passed item with a fixed Rust test name."
    );
}
