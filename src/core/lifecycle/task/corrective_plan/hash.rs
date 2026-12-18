use super::{
    CorrectivePlanItemV1, CorrectivePlanV1, FailedChecklistFindingBindingV1,
    FailedChecklistRemediationV1, plan_items_sha256,
};

#[test]
fn checklist_digest_preserves_ordinary_hash_and_anchors_failed_mapping_after_reload() {
    let items = vec![
        CorrectivePlanItemV1 {
            item_uid: "00000000-0000-4000-8000-000000000001".into(),
            instruction: "require-new-rust-tests Preserve the first checklist item".into(),
        },
        CorrectivePlanItemV1 {
            item_uid: "00000000-0000-4000-8000-000000000002".into(),
            instruction: "Preserve the second checklist item".into(),
        },
    ];
    assert_eq!(
        plan_items_sha256(&items, None),
        super::digest(&items),
        "ordinary checklist anchors retain their existing digest"
    );

    let prior_plan = CorrectivePlanV1 {
        decision_uid: "00000000-0000-4000-8000-000000000003".into(),
        source_message_id: "synthetic-source".into(),
        source_context_sha256: "a".repeat(64),
        direction_sha256: "b".repeat(64),
        task_spec_sha256: "c".repeat(64),
        approved_plan_sha256: "d".repeat(64),
        rejected_head_sha: "e".repeat(40),
        rejected_diff_sha256: "f".repeat(64),
        rejected_subject_sha256: "1".repeat(64),
        rejected_receipt_uid: "00000000-0000-4000-8000-000000000004".into(),
        blocking_finding_ids: vec!["finding-a".into(), "finding-b".into()],
        prior_review_bindings: Vec::new(),
        prior_grant: crate::core::lifecycle::ConsolidatedRepairAuthorizationV1 {
            task_uid: "00000000-0000-4000-8000-000000000007".into(),
            approved_plan_sha256: "d".repeat(64),
            source_message_id: "synthetic-grant".into(),
            source_context_sha256: "8".repeat(64),
            direction_decision_uid: "00000000-0000-4000-8000-000000000008".into(),
            direction_revision: 1,
            direction_created_at_unix_ms: 1,
            direction_sha256: "9".repeat(64),
            review_receipt_uid: "00000000-0000-4000-8000-000000000009".into(),
            review_subject_sha256: "a".repeat(64),
            review_diff_sha256: "b".repeat(64),
            reviewed_head_sha: "c".repeat(40),
            blocking_finding_ids: vec!["finding-prior".into()],
            authorized_at_revision: 1,
            consumed: true,
            prior_review_bindings: Vec::new(),
            corrective_plan: None,
        },
        items: items.clone(),
        failed_checklist: None,
    };
    let mut failed = FailedChecklistRemediationV1 {
        prior_plan: Box::new(prior_plan),
        prior_decision_uid: "00000000-0000-4000-8000-000000000003".into(),
        rejected_receipt_uid: "00000000-0000-4000-8000-000000000005".into(),
        rejected_head_sha: "2".repeat(40),
        rejected_diff_sha256: "3".repeat(64),
        rejected_subject_sha256: "4".repeat(64),
        blocking_finding_ids: vec!["finding-a".into(), "finding-b".into()],
        review_receipt_sha256: "5".repeat(64),
        revised_decision_uid: "00000000-0000-4000-8000-000000000006".into(),
        revised_direction_text: "repair-checklist item-1 changed item-2 unchanged".into(),
        prior_item_uids: items.iter().map(|item| item.item_uid.clone()).collect(),
        failed_item_indexes: vec![0, 1],
        bindings: vec![
            FailedChecklistFindingBindingV1 {
                finding_id: "finding-a".into(),
                prior_item_index: 0,
                prior_item_uid: items[0].item_uid.clone(),
            },
            FailedChecklistFindingBindingV1 {
                finding_id: "finding-b".into(),
                prior_item_index: 1,
                prior_item_uid: items[1].item_uid.clone(),
            },
        ],
    };
    let original = plan_items_sha256(&items, Some(&failed)).unwrap();
    let mut reloaded: FailedChecklistRemediationV1 =
        serde_json::from_slice(&serde_json::to_vec(&failed).unwrap()).unwrap();
    reloaded.bindings[0].finding_id = "finding-b".into();
    reloaded.bindings[1].finding_id = "finding-a".into();
    assert_ne!(
        original,
        plan_items_sha256(&items, Some(&reloaded)).unwrap()
    );

    failed.bindings[0].finding_id = "finding-b".into();
    failed.bindings[1].finding_id = "finding-a".into();
    assert_ne!(original, plan_items_sha256(&items, Some(&failed)).unwrap());
}
