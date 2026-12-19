use super::*;

fn checklist() -> crate::ui::task_detail::FailedChecklistView {
    crate::ui::task_detail::FailedChecklistView {
        prior_decision_uid: "00000000-0000-4000-8000-000000000001".into(),
        review_sha256: "a".repeat(64),
        evidence_correction: false,
        alias_proofs: Vec::new(),
        items: vec![
            crate::ui::task_detail::FailedChecklistItemView {
                prior_item_uid: "00000000-0000-4000-8000-000000000002".into(),
                instruction: "Keep the public API stable require-new-rust-tests".into(),
                finding_ids: Vec::new(),
            },
            crate::ui::task_detail::FailedChecklistItemView {
                prior_item_uid: "00000000-0000-4000-8000-000000000003".into(),
                instruction: "Handle invalid input".into(),
                finding_ids: vec!["finding-1".into()],
            },
        ],
    }
}

fn evidence_correction() -> crate::ui::task_detail::FailedChecklistView {
    let mut checklist = checklist();
    checklist.evidence_correction = true;
    checklist.alias_proofs = vec![crate::ui::task_detail::FailedChecklistAliasProofView {
        item_index: 1,
        item_uid: checklist.items[1].prior_item_uid.clone(),
        changed_path: "src/parser.rs".into(),
        test_name: "test_direct_alias".into(),
        source_blob_sha256: "b".repeat(64),
    }];
    checklist
}

#[test]
fn builds_full_checklist_preserving_original_and_passed_text() {
    let revised = build_revised_instructions(
        &checklist(),
        &[
            String::new(),
            "Return a clear error. require-source-change=src/parser.rs require-new-rust-test=rejects_invalid_input".into(),
        ],
    )
    .unwrap();
    assert_eq!(
        revised,
        vec![
            "Keep the public API stable require-new-rust-tests".to_owned(),
            "Handle invalid input Return a clear error. require-source-change=src/parser.rs require-new-rust-test=rejects_invalid_input".to_owned()
        ]
    );
}

#[test]
fn approval_is_bound_to_the_exact_valid_candidate() {
    let candidate = vec!["approved instructions".to_owned()];
    let changed = vec!["edited instructions".to_owned()];
    assert!(approval_matches_candidate(
        true,
        Some(&candidate),
        Some(&candidate)
    ));
    assert!(!approval_matches_candidate(
        true,
        Some(&candidate),
        Some(&changed)
    ));
    assert!(!approval_matches_candidate(true, Some(&candidate), None));
    assert!(!approval_matches_candidate(
        false,
        Some(&candidate),
        Some(&candidate)
    ));
}

#[test]
fn requires_every_failed_item_addition() {
    for addition in ["  ", "Only prose"] {
        assert!(
            build_revised_instructions(&checklist(), &[String::new(), addition.into()]).is_err()
        );
    }
}

#[test]
fn rejects_invalid_source_and_test_markers() {
    for addition in [
        "Do it require-source-change=tests/fixture.rs require-new-rust-test=valid_test",
        "Do it require-source-change=src/one.rs require-new-rust-test=valid_test require-new-rust-test=second_test",
        "Do it require-source-change=src/one.rs require-new-rust-test=not-valid",
        "Do it require-new-rust-test=valid_test require-source-change=src/one.rs repair-checklist",
    ] {
        assert!(
            build_revised_instructions(&checklist(), &[String::new(), addition.into()]).is_err()
        );
    }
}

#[test]
fn rejects_multiple_source_markers_within_one_failed_item() {
    let addition = "Fix it require-source-change=src/one.rs require-source-change=src/two.rs require-new-rust-test=valid_test";
    assert!(build_revised_instructions(&checklist(), &[String::new(), addition.into()]).is_err());
}

#[test]
fn rejects_reused_test_names_across_failed_items() {
    let mut checklist = checklist();
    checklist.items[0].finding_ids.push("finding-2".into());
    let first = "Fix one require-source-change=src/one.rs require-new-rust-test=repairs_input";
    let second = "Fix two require-source-change=src/two.rs require-new-rust-test=repairs_input";
    assert!(build_revised_instructions(&checklist, &[first.into(), second.into()]).is_err());
}

#[test]
fn allows_shared_source_paths_across_failed_items_with_distinct_tests() {
    let mut checklist = checklist();
    checklist.items[0].finding_ids.push("finding-2".into());
    let first = "Fix one require-source-change=src/shared.rs require-new-rust-test=repairs_first";
    let second = "Fix two require-source-change=src/shared.rs require-new-rust-test=repairs_second";
    assert!(build_revised_instructions(&checklist, &[first.into(), second.into()]).is_ok());
}

#[test]
fn requires_the_original_first_instruction_test_requirement() {
    let mut checklist = checklist();
    checklist.items[0].instruction = "Keep the public API stable".into();
    assert!(build_revised_instructions(
        &checklist,
        &[
            String::new(),
            "Return an error require-source-change=src/parser.rs require-new-rust-test=rejects_invalid_input".into(),
        ]
    )
    .is_err());
}

#[test]
fn rejects_invalid_or_ambiguous_bindings() {
    let mut invalid = checklist();
    invalid.items[1].prior_item_uid = invalid.items[0].prior_item_uid.clone();
    assert!(!valid_binding(&invalid));
    invalid = checklist();
    invalid.review_sha256 = "bad".into();
    assert!(!valid_binding(&invalid));
    invalid = checklist();
    invalid.items[1].finding_ids.clear();
    assert!(!valid_binding(&invalid));
}

#[test]
fn evidence_correction_binding_requires_a_valid_proof_for_a_failed_item() {
    let mut checklist = evidence_correction();
    assert!(valid_binding(&checklist));
    checklist.alias_proofs[0].item_index = 0;
    assert!(!valid_binding(&checklist));
    checklist = evidence_correction();
    checklist.alias_proofs[0].source_blob_sha256 = "bad".into();
    assert!(!valid_binding(&checklist));
}

#[test]
fn evidence_correction_replaces_only_failed_items_and_keeps_passed_text_exact() {
    let checklist = evidence_correction();
    let replacements = vec![
        String::new(),
        "Handle the invalid record. require-source-change=src/parser.rs require-new-rust-test=rejects_invalid_record require-test-calls=parse_record,assert_rejected".into(),
    ];
    let revised =
        super::evidence_correction::build_instructions(&checklist, &replacements).unwrap();
    assert_eq!(revised[0], checklist.items[0].instruction);
    assert_eq!(
        revised[1],
        "Handle the invalid record. require-source-change=src/parser.rs require-new-rust-test=rejects_invalid_record require-test-calls=parse_record,assert_rejected"
    );
    assert!(!revised[1].starts_with(&checklist.items[1].instruction));
}

#[test]
fn evidence_correction_requires_all_markers_and_unique_fresh_test_names() {
    let checklist = evidence_correction();
    for replacement in [
        "Resolve it require-source-change=src/parser.rs require-new-rust-test=fix_it",
        "Resolve it require-source-change=src/parser.rs require-test-calls=call,assert",
        "Resolve it require-new-rust-test=fix_it require-test-calls=call,assert",
        "Resolve it require-source-change=src/parser.rs require-new-rust-test=fix_it require-test-calls=call",
        "Resolve it require-source-change=src/parser.rs require-new-rust-test=fix_it require-new-rust-test=second require-test-calls=call,assert",
    ] {
        assert!(
            super::evidence_correction::build_instructions(
                &checklist,
                &[String::new(), replacement.into()]
            )
            .is_err()
        );
    }
}

#[test]
fn evidence_correction_rejects_passed_fixed_test_obligations() {
    let mut checklist = evidence_correction();
    checklist.items[0]
        .instruction
        .push_str(" require-new-rust-test=prior_passed_test");
    assert!(super::evidence_correction::build_instructions(
        &checklist,
        &[
            String::new(),
            "Repair it require-source-change=src/parser.rs require-new-rust-test=fresh_test require-test-calls=repair_it,assert_it".into(),
        ],
    )
    .is_err());
}

#[test]
fn evidence_correction_allows_passed_items_without_fixed_test_names() {
    let checklist = evidence_correction();
    assert!(super::evidence_correction::build_instructions(
        &checklist,
        &[
            String::new(),
            "Repair it require-source-change=src/parser.rs require-new-rust-test=fresh_test require-test-calls=repair_it,assert_it".into(),
        ],
    )
    .is_ok());
}

#[test]
fn evidence_correction_binds_sources_and_fresh_tests_to_each_prior_item() {
    let mut checklist = evidence_correction();
    checklist.items[0].finding_ids.push("finding-2".into());
    checklist.items[0]
        .instruction
        .push_str(" require-source-change=src/one.rs require-new-rust-test=prior_one");
    checklist.items[1]
        .instruction
        .push_str(" require-source-change=src/two.rs require-new-rust-test=prior_two");
    let first = "Repair one require-new-rust-tests require-source-change=src/one.rs require-new-rust-test=fresh_one require-test-calls=repair_one,assert_one";
    let second = "Repair two require-source-change=src/two.rs require-new-rust-test=fresh_two require-test-calls=repair_two,assert_two";

    let revised =
        super::evidence_correction::build_instructions(&checklist, &[first.into(), second.into()])
            .unwrap();
    assert_eq!(revised, vec![first.to_owned(), second.to_owned()]);
    assert!(
        super::evidence_correction::build_instructions(
            &checklist,
            &[first.replace("src/one.rs", "src/other.rs"), second.into()],
        )
        .is_err()
    );
    assert!(
        super::evidence_correction::build_instructions(
            &checklist,
            &[
                first.replace("src/one.rs", "src/two.rs"),
                second.replace("src/two.rs", "src/one.rs"),
            ],
        )
        .is_err()
    );
    assert!(
        super::evidence_correction::build_instructions(
            &checklist,
            &[first.replace("fresh_one", "prior_one"), second.into()],
        )
        .is_err()
    );
}
