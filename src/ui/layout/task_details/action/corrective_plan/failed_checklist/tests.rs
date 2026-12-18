use super::*;

fn checklist() -> crate::ui::task_detail::FailedChecklistView {
    crate::ui::task_detail::FailedChecklistView {
        prior_decision_uid: "00000000-0000-4000-8000-000000000001".into(),
        review_sha256: "a".repeat(64),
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
