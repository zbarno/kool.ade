pub(super) fn instructions(evidence_correction: bool) -> Vec<String> {
    if evidence_correction {
        vec![
            "require-new-rust-tests first item require-source-change=src/example.rs require-new-rust-test=unique_fresh_name require-test-calls=normalize,second_call".into(),
            "fresh replacement instructions require-source-change=src/example.rs require-new-rust-test=unique_other_name require-test-calls=normalize,second_call".into(),
        ]
    } else {
        vec![
            "require-new-rust-tests first item require-source-change=src/example.rs require-new-rust-test=test_revised_whitespace_case".into(),
            "second item require-source-change=src/example.rs require-new-rust-test=test_revised_ascii_case".into(),
        ]
    }
}

pub(super) fn assert_mismatched_proof_refused(
    project: &mut crate::app::session::Project,
    ticket: &str,
    binding: &crate::ui::task_detail::CorrectivePlanAdoptionBinding,
    instructions: &[String],
    store: &crate::artifacts::planning_store::PlanningStore,
    planning_item_uid: &str,
    before: (
        &[crate::core::planning_work::Work],
        &crate::core::lifecycle::TaskRecord,
    ),
) {
    let mut mismatched_proof = binding.clone();
    mismatched_proof
        .failed_checklist
        .as_mut()
        .unwrap()
        .alias_proofs[0]
        .source_blob_sha256 = "0".repeat(64);
    assert!(
        super::super::corrective_plan::adopt(project, ticket, &mismatched_proof, instructions)
            .is_err()
    );
    assert_eq!(
        serde_json::to_value(crate::core::planning_work::load(store).unwrap()).unwrap(),
        serde_json::to_value(before.0).unwrap()
    );
    let after_proof_rejection = crate::core::lifecycle::LifecycleStore::new(store)
        .task_for_planning_item(planning_item_uid)
        .unwrap()
        .unwrap();
    assert_eq!(&after_proof_rejection, before.1);
}
