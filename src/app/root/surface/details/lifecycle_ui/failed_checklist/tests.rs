use super::*;

fn view() -> FailedChecklistView {
    FailedChecklistView {
        prior_decision_uid: "decision".into(),
        review_sha256: "a".repeat(64),
        evidence_correction: false,
        alias_proofs: Vec::new(),
        items: Vec::new(),
    }
}

#[test]
fn direct_alias_proofs_must_bind_a_failed_item_in_the_current_plan() {
    let plan_items = vec![
        crate::core::lifecycle::CorrectivePlanItemV1 {
            item_uid: "item-0".into(),
            instruction: "passed".into(),
        },
        crate::core::lifecycle::CorrectivePlanItemV1 {
            item_uid: "item-1".into(),
            instruction: "failed".into(),
        },
    ];
    let items = vec![
        FailedChecklistItemView {
            prior_item_uid: "item-0".into(),
            instruction: "passed".into(),
            finding_ids: Vec::new(),
        },
        FailedChecklistItemView {
            prior_item_uid: "item-1".into(),
            instruction: "failed".into(),
            finding_ids: vec!["finding-1".into()],
        },
    ];
    let proof = crate::ui::task_detail::FailedChecklistAliasProofView {
        item_index: 1,
        item_uid: "item-1".into(),
        changed_path: "src/synthetic.rs".into(),
        test_name: "test_direct_alias".into(),
        source_blob_sha256: "a".repeat(64),
    };

    assert!(proofs_bind_failed_items(
        &plan_items,
        &items,
        std::slice::from_ref(&proof)
    ));
    let mut wrong_item = proof;
    wrong_item.item_index = 0;
    assert!(!proofs_bind_failed_items(
        &plan_items,
        &items,
        std::slice::from_ref(&wrong_item)
    ));
}

fn item(instruction: &str, finding_ids: &[&str]) -> FailedChecklistItemView {
    FailedChecklistItemView {
        prior_item_uid: "item".into(),
        instruction: instruction.into(),
        finding_ids: finding_ids
            .iter()
            .map(|finding| (*finding).into())
            .collect(),
    }
}

#[test]
fn evidence_correction_projection_blocks_passed_items_with_fixed_test_names() {
    let mut checklist = view();
    checklist.evidence_correction = true;
    checklist
        .items
        .push(item("passed require-new-rust-test=prior_test", &[]));

    assert!(!super::eligibility::allows_evidence_correction_action(
        &checklist
    ));
}

#[test]
fn evidence_correction_projection_allows_unfixed_passed_items_and_all_failed_items() {
    let mut checklist = view();
    checklist.evidence_correction = true;
    checklist.items.push(item("passed item", &[]));
    checklist.items.push(item(
        "failed require-new-rust-test=prior_test",
        &["finding-a"],
    ));

    assert!(super::eligibility::allows_evidence_correction_action(
        &checklist
    ));
}

#[test]
fn invalidation_evicts_only_the_task_preview_and_pending_load() {
    let mut state = Cache {
        successful: HashMap::from([
            ("root\0ticket\0task-a\0rev".into(), (Instant::now(), view())),
            ("root\0ticket\0task-b\0rev".into(), (Instant::now(), view())),
        ]),
        loading: HashMap::from([
            ("root\0ticket\0task-a\0rev".into(), 4),
            ("root\0ticket\0task-b\0rev".into(), 5),
        ]),
        retry_after: HashMap::from([
            ("root\0ticket\0task-a\0rev".into(), Instant::now()),
            ("root\0ticket\0task-b\0rev".into(), Instant::now()),
        ]),
    };

    evict_task_entries(&mut state, "root\0ticket\0task-a\0");

    assert!(
        state
            .successful
            .keys()
            .all(|key| key.starts_with("root\0ticket\0task-b\0"))
    );
    assert_eq!(
        state.loading,
        HashMap::from([("root\0ticket\0task-b\0rev".into(), 5)])
    );
    assert!(
        state
            .retry_after
            .keys()
            .all(|key| key.starts_with("root\0ticket\0task-b\0"))
    );
}

#[test]
fn unrelated_load_completion_is_kept_after_task_eviction() {
    let key_a = "root\0ticket\0task-a\0rev";
    let key_b = "root\0ticket\0task-b\0rev";
    let mut state = Cache {
        successful: HashMap::new(),
        loading: HashMap::from([(key_a.into(), 4), (key_b.into(), 5)]),
        retry_after: HashMap::new(),
    };

    evict_task_entries(&mut state, "root\0ticket\0task-a\0");
    complete_load(&mut state, key_b, 5, Some(view()));

    assert!(state.loading.is_empty());
    assert!(state.successful.contains_key(key_b));
}

#[test]
fn stale_completion_cannot_replace_a_new_load_for_the_same_task() {
    let key = "root\0ticket\0task-a\0rev";
    let mut state = Cache {
        successful: HashMap::new(),
        loading: HashMap::from([(key.into(), 9)]),
        retry_after: HashMap::new(),
    };

    complete_load(&mut state, key, 4, Some(view()));

    assert_eq!(state.loading.get(key), Some(&9));
    assert!(state.successful.is_empty());

    complete_load(&mut state, key, 9, Some(view()));
    assert!(state.loading.is_empty());
    assert!(state.successful.contains_key(key));
}

#[test]
fn failed_read_is_cached_for_a_bounded_negative_ttl() {
    let key = "root\0ticket\0task-a\0rev";
    let mut state = Cache {
        successful: HashMap::new(),
        loading: HashMap::from([(key.into(), 9)]),
        retry_after: HashMap::new(),
    };
    let before = Instant::now();

    complete_load(&mut state, key, 9, None);
    let after = Instant::now();

    let retry_at = state.retry_after.get(key).expect("failed read is cached");
    assert!((before + CACHE_TTL..=after + CACHE_TTL).contains(retry_at));
    assert!(state.successful.is_empty());
}
