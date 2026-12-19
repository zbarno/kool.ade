use super::*;

pub(crate) fn direction(text: &str) -> crate::core::planning_work::TaskDecisionRecordV1 {
    use crate::core::planning_work::TaskDecisionRecordV1;
    use sha2::Digest as _;
    let task = "00000000-0000-4000-8000-000000000010";
    let mut value: TaskDecisionRecordV1 = serde_json::from_value(serde_json::json!({
        "schemaVersion": 1, "decisionUid": "00000000-0000-4000-8000-000000000011", "taskUid": task,
        "taskIntentUid": "00000000-0000-4000-8000-000000000012", "taskIntentCycleUid": null,
        "featureUid": "00000000-0000-4000-8000-000000000013", "taskSpecSha256": "a".repeat(64),
        "approvedPlanSha256": "b".repeat(64), "sourceMessageId": "direction-message", "sourceContextSha256": "c".repeat(64),
        "source": "explicit_implementation_direction", "authority": "user", "authorizationReceipt": {
            "schemaVersion": 1, "receiptUid": "00000000-0000-4000-8000-000000000014", "taskUid": task,
            "taskIntentUid": "00000000-0000-4000-8000-000000000012", "featureUid": "00000000-0000-4000-8000-000000000013",
            "taskSpecSha256": "a".repeat(64), "approvedPlanSha256": "b".repeat(64), "sourceContextSha256": "c".repeat(64),
            "sourceMessageId": "direction-message", "subjectSha256": "", "recordedAtUnixMs": 1
        }, "affectedRequirementIds": [], "createdAtUnixMs": 1, "createdRevision": 1, "status": "active", "text": text
    })).unwrap();
    value.authorization_receipt.subject_sha256 =
        format!("{:x}", sha2::Sha256::digest(text.as_bytes()));
    value
}

#[test]
fn parses_only_current_exact_contiguous_checklist_tokens() {
    let uid = "00000000-0000-4000-8000-000000000011";
    assert_eq!(
        items(
            Some(&direction("fix issues repair-checklist item-1 item-2")),
            Some(uid)
        )
        .unwrap(),
        Some(vec![1, 2])
    );
    assert_eq!(
        items(Some(&direction("item-1 item-2")), Some(uid)).unwrap(),
        None
    );
    for text in [
        "repair-checklist item-1 item-3",
        "repair-checklist item-1 item-2,",
        "repair-checklist item-1 item-1",
        "repair-checklist item-1 item-13",
        "repair-checklist item-01 item-2",
    ] {
        assert!(items(Some(&direction(text)), Some(uid)).is_err());
    }
    assert!(
        items(
            Some(&direction("repair-checklist item-1 item-2")),
            Some("00000000-0000-4000-8000-000000000099")
        )
        .is_err()
    );
}

#[test]
fn source_change_markers_require_the_new_test_gate_but_legacy_text_is_accepted() {
    assert!(preflight_source_change_markers("operator direction").is_ok());
    assert!(
        preflight_source_change_markers(
            "ordinary prose mentions require-new-rust-tests, as an example"
        )
        .is_ok()
    );
    assert!(
        preflight_source_change_markers(
            "repair-checklist item-1 require-source-change=src/main.rs item-2 recover"
        )
        .is_err()
    );
    assert!(preflight_source_change_markers(
        "require-new-rust-tests repair-checklist item-1 require-source-change=src/main.rs item-2 recover"
    )
    .is_ok());
}

#[test]
fn new_test_marker_requires_an_exact_standalone_token() {
    assert!(!requires_new_rust_tests(Some(&direction(
        "ordinary prose mentions require-new-rust-tests, as an example"
    ))));
    assert!(requires_new_rust_tests(Some(&direction(
        "repair-checklist require-new-rust-tests item-1 item-2"
    ))));
}

#[test]
fn required_test_markers_bind_distinct_item_names_and_accept_exact_report_leaf_names() {
    let uid = "00000000-0000-4000-8000-000000000011";
    let parsed = parse(
        Some(&direction(
            "require-new-rust-tests repair-checklist item-1 require-source-change=src/main.rs require-new-rust-test=loads_state item-2 require-new-rust-test=recovers_state",
        )),
        Some(uid),
    )
    .unwrap()
    .unwrap();
    assert_eq!(
        parsed.required_tests.get(&1).map(String::as_str),
        Some("loads_state")
    );
    assert_eq!(
        parsed.required_tests.get(&2).map(String::as_str),
        Some("recovers_state")
    );
    assert!(required_test_name_matches("loads_state", "loads_state"));
    assert!(required_test_name_matches(
        "loads_state",
        "repair::tests::loads_state"
    ));
    assert!(!required_test_name_matches(
        "loads_state",
        "repair::tests::different_test"
    ));
    assert!(!required_test_name_matches(
        "loads_state",
        "repair::tests::loads_state!"
    ));
}

#[test]
fn required_test_markers_reject_malformed_misplaced_duplicate_and_unopted_forms() {
    let uid = "00000000-0000-4000-8000-000000000011";
    let long_name = "a".repeat(257);
    for text in [
        "repair-checklist item-1 require-new-rust-test=loads_state item-2 preserve",
        "require-new-rust-tests repair-checklist require-new-rust-test=loads_state item-1 one item-2 two",
        "require-new-rust-tests repair-checklist item-1 require-new-rust-test= item-2 two",
        "require-new-rust-tests repair-checklist item-1 require-new-rust-test=9invalid item-2 two",
        "require-new-rust-tests repair-checklist item-1 require-new-rust-test=_ item-2 two",
        "require-new-rust-tests repair-checklist item-1 require-new-rust-test=first require-new-rust-test=second item-2 two",
        "require-new-rust-tests repair-checklist item-1 require-new-rust-test=same item-2 require-new-rust-test=same",
        "repair-checklist require-new-rust-test=loads_state item-1 one item-2 two",
    ] {
        assert!(parse(Some(&direction(text)), Some(uid)).is_err(), "{text}");
    }
    assert!(parse(
        Some(&direction(&format!(
            "require-new-rust-tests repair-checklist item-1 require-new-rust-test={long_name} item-2 two"
        ))),
        Some(uid)
    )
    .is_err());
}

#[test]
fn required_test_marker_allows_partial_item_opt_in() {
    let uid = "00000000-0000-4000-8000-000000000011";
    let parsed = parse(
        Some(&direction(
            "require-new-rust-tests repair-checklist item-1 require-new-rust-test=loads_state item-2 preserve",
        )),
        Some(uid),
    )
    .unwrap()
    .unwrap();
    assert_eq!(
        parsed.required_tests.get(&1).map(String::as_str),
        Some("loads_state")
    );
    assert!(!parsed.required_tests.contains_key(&2));
}

#[test]
fn required_test_calls_parse_as_bounded_distinct_item_evidence() {
    let uid = "00000000-0000-4000-8000-000000000011";
    let parsed = parse(
        Some(&direction(
            "require-new-rust-tests repair-checklist item-1 require-new-rust-test=regression require-test-calls=load_state,Repository_save item-2 preserve",
        )),
        Some(uid),
    )
    .unwrap()
    .unwrap();
    assert_eq!(
        parsed.required_test_calls.get(&1),
        Some(&vec!["load_state".to_owned(), "Repository_save".to_owned()])
    );
    assert!(!parsed.required_test_calls.contains_key(&2));
    assert!(preflight_source_change_markers(
        "require-new-rust-tests repair-checklist item-1 require-test-calls=load_state item-2 preserve"
    )
    .is_ok());
}

#[test]
fn required_test_calls_reject_malformed_duplicate_and_misplaced_markers() {
    let uid = "00000000-0000-4000-8000-000000000011";
    for text in [
        "require-new-rust-tests repair-checklist item-1 require-test-calls= item-2 preserve",
        "require-new-rust-tests repair-checklist item-1 require-test-calls=load_state, item-2 preserve",
        "require-new-rust-tests repair-checklist item-1 require-test-calls=load_state,load_state item-2 preserve",
        "require-new-rust-tests repair-checklist item-1 require-test-calls=9invalid item-2 preserve",
        "require-new-rust-tests repair-checklist item-1 require-test-calls=load_state,,save_state item-2 preserve",
        "require-new-rust-tests repair-checklist item-1 require-test-calls=if item-2 preserve",
        "require-new-rust-tests repair-checklist item-1 require-test-calls=async item-2 preserve",
        "require-new-rust-tests repair-checklist item-1 require-test-calls=load_state require-test-calls=save_state item-2 preserve",
        "require-test-calls=load_state require-new-rust-tests repair-checklist item-1 one item-2 two",
        "repair-checklist item-1 require-test-calls=load_state item-2 preserve",
    ] {
        assert!(parse(Some(&direction(text)), Some(uid)).is_err(), "{text}");
        assert!(preflight_source_change_markers(text).is_err(), "{text}");
    }
    let too_many = (0..9)
        .map(|index| format!("call_{index}"))
        .collect::<Vec<_>>()
        .join(",");
    let too_long = "a".repeat(65);
    for calls in [too_many, too_long] {
        let text = format!(
            "require-new-rust-tests repair-checklist item-1 require-test-calls={calls} item-2 preserve"
        );
        assert!(parse(Some(&direction(&text)), Some(uid)).is_err());
    }
}

#[test]
fn legacy_unmarked_checklists_and_source_marker_rules_remain_compatible() {
    let uid = "00000000-0000-4000-8000-000000000011";
    let parsed = parse(
        Some(&direction(
            "repair-checklist item-1 fix item-2 preserve recovery",
        )),
        Some(uid),
    )
    .unwrap()
    .unwrap();
    assert!(parsed.required_sources.is_empty());
    assert!(parsed.required_tests.is_empty());

    for text in [
        "repair-checklist item-1 require-source-change item-2 recover",
        "require-new-rust-tests repair-checklist item-1 require-source-change=src/main.rs require-source-change=src/lib.rs item-2 recover",
        "require-new-rust-tests repair-checklist require-source-change=src/main.rs item-1 fix item-2 recover",
    ] {
        assert!(parse(Some(&direction(text)), Some(uid)).is_err(), "{text}");
    }
    assert!(!safe_required_source_path("src/foo_TESTS.rs"));
    assert!(!safe_required_source_path("src/foo-tests.rs"));
    assert!(!safe_required_source_path("src/foo/test_support.rs"));
    assert!(!safe_required_source_path("src/foo/test-support/mod.rs"));
}
