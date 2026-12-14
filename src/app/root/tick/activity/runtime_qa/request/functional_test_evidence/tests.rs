use super::*;

fn receipt() -> crate::project_runtime::RuntimeReceiptV1 {
    crate::project_runtime::RuntimeReceiptV1 {
        schema_version: 1,
        receipt_id: "00000000-0000-4000-8000-000000000001".into(),
        operation: RuntimeOperation::Test,
        task_id: "00000000-0000-4000-8000-000000000002".into(),
        target_id: "target-web".into(),
        source_sha: "a".repeat(40),
        recipe_id: Some("approved-test".into()),
        state: RuntimeReceiptState::Passed,
        exit_code: Some(0),
        artifact_hashes: Default::default(),
        prepared_dependency_ids: Vec::new(),
        log_reference: Some("00000000-0000-4000-8000-000000000003".into()),
        observed_at_unix_ms: 1,
    }
}

#[test]
fn absent_stale_and_swapped_test_receipts_are_not_subject_evidence() {
    let expected = receipt();
    let required = Vec::new();
    let matches = |candidate: &crate::project_runtime::RuntimeReceiptV1| {
        receipt_matches_binding(
            candidate,
            &expected.task_id,
            &expected.target_id,
            &expected.source_sha,
            expected.recipe_id.as_deref().unwrap(),
            &required,
        )
    };

    assert!(matches(&expected));

    let mut malformed_id = expected.clone();
    malformed_id.receipt_id = "fabricated-receipt".into();
    assert!(!matches(&malformed_id));

    let mut stale = expected.clone();
    stale.source_sha = "b".repeat(40);
    assert!(!matches(&stale));

    let mut swapped_task = expected.clone();
    swapped_task.task_id = "00000000-0000-4000-8000-000000000004".into();
    assert!(!matches(&swapped_task));

    let mut swapped_recipe = expected.clone();
    swapped_recipe.recipe_id = Some("another-approved-test".into());
    assert!(!matches(&swapped_recipe));
}

#[test]
fn mixed_test_output_rejects_failed_runs_and_keeps_only_passed_names() {
    let passing = event_results::named_test_results_from_output(
        "test module::passed ... ok\ntest module::ignored ... ignored\ntest result: ok. 1 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out",
    )
    .unwrap()
    .unwrap();
    assert_eq!(passing, ["test module::passed ... ok"]);

    assert!(event_results::named_test_results_from_output(
        "test module::passed ... ok\ntest module::failed ... FAILED\ntest result: FAILED. 1 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out",
    )
    .unwrap()
    .is_none());
    assert!(event_results::named_test_results_from_output(
        "test module::ignored ... ignored\ntest result: ok. 0 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out",
    )
    .unwrap()
    .is_none());
}

#[test]
fn test_output_requires_a_matching_unambiguous_libtest_summary() {
    assert!(
        event_results::named_test_results_from_output("test module::passed ... ok")
            .unwrap()
            .is_none()
    );
    assert!(event_results::named_test_results_from_output(
        "test module::passed ... ok\ntest result: ok. 1 passed; 10 failed; 0 ignored; 0 measured; 0 filtered out"
    )
    .unwrap()
    .is_none());
    assert!(event_results::named_test_results_from_output(
        "test module::bogus ... junk ok\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out"
    )
    .unwrap()
    .is_none());
}

#[test]
fn accepts_cargo_libtest_summary_with_finished_duration() {
    let output = "test unit::alpha ... ok\ntest unit::beta ... ok\ntest unit::gamma ... ok\ntest unit::delta ... ok\ntest unit::epsilon ... ok\ntest unit::zeta ... ok\ntest result: ok. 6 passed; 0 failed; 0 ignored; 0 measured; 4701 filtered out; finished in 1.69s";

    let results = event_results::named_test_results_from_output(output)
        .unwrap()
        .unwrap();
    assert_eq!(results.len(), 6);
    assert_eq!(results[0], "test unit::alpha ... ok");

    assert!(event_results::named_test_results_from_output(
        "test unit::alpha ... ok\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 1e3s"
    )
    .unwrap()
    .is_none());
}

#[test]
fn test_failure_after_result_cap_still_rejects_output() {
    let mut output = (0..=128)
        .map(|index| format!("test module::passed_{index} ... ok\n"))
        .collect::<String>();
    output.push_str("test module::late_failure ... FAILED\n");
    output.push_str(
        "test result: FAILED. 129 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out",
    );

    assert!(
        event_results::named_test_results_from_output(&output)
            .unwrap()
            .is_none()
    );
}

#[test]
fn mixed_receipts_keep_only_the_current_approved_test_subject() {
    let current = receipt();
    let mut unrelated = current.clone();
    unrelated.receipt_id = "00000000-0000-4000-8000-000000000006".into();
    unrelated.target_id = "another-target".into();
    unrelated.observed_at_unix_ms = 99;

    let absent = Vec::<crate::project_runtime::RuntimeReceiptV1>::new();
    assert!(absent.iter().all(|candidate| {
        !receipt_matches_binding(
            candidate,
            &current.task_id,
            &current.target_id,
            &current.source_sha,
            current.recipe_id.as_deref().unwrap(),
            &[],
        )
    }));

    let receipts = [current.clone(), unrelated];
    let selected = receipts
        .iter()
        .filter(|candidate| {
            receipt_matches_binding(
                candidate,
                &current.task_id,
                &current.target_id,
                &current.source_sha,
                current.recipe_id.as_deref().unwrap(),
                &[],
            )
        })
        .collect::<Vec<_>>();

    assert_eq!(selected.len(), 1);
    assert_eq!(selected[0].receipt_id, current.receipt_id);
}

#[test]
fn receipt_dependencies_must_equal_the_approved_target_dependencies() {
    let mut candidate = receipt();
    candidate.prepared_dependency_ids = vec!["dependency-a".into()];
    assert!(receipt_matches_binding(
        &candidate,
        &candidate.task_id,
        &candidate.target_id,
        &candidate.source_sha,
        candidate.recipe_id.as_deref().unwrap(),
        &["dependency-a".into()],
    ));
    candidate
        .prepared_dependency_ids
        .push("unapproved-extra".into());
    assert!(!receipt_matches_binding(
        &candidate,
        &candidate.task_id,
        &candidate.target_id,
        &candidate.source_sha,
        candidate.recipe_id.as_deref().unwrap(),
        &["dependency-a".into()],
    ));
}

#[test]
fn execution_target_is_local_without_reusing_application_target_identity() {
    let local = crate::execution::contract::ExecutionTarget::local();
    assert!(is_local_execution_target(&local));
    assert_eq!(receipt().target_id, "target-web");
    assert_ne!(local.target_id, "target-web");

    let remote =
        crate::execution::contract::ExecutionTarget::remote("00000000-0000-4000-8000-000000000009");
    assert!(!is_local_execution_target(&remote));
}

#[test]
fn dependency_ids_require_both_approved_target_and_receipt_membership() {
    assert!(same_ids(
        &["dependency-a".into(), "dependency-b".into()],
        &["dependency-b".into(), "dependency-a".into()],
    ));
    assert!(!same_ids(
        &["dependency-a".into()],
        &["dependency-a".into(), "dependency-extra".into()],
    ));
    assert!(!same_ids(
        &["dependency-a".into(), "dependency-a".into()],
        &["dependency-a".into(), "dependency-b".into()],
    ));
    let approved = vec!["dependency-a".to_owned()];
    let prepared = approved.clone();
    assert!(dependency_ids_are_approved(
        &["dependency-a"],
        &approved,
        &prepared
    ));
    assert!(!dependency_ids_are_approved(
        &["dependency-b"],
        &approved,
        &prepared
    ));
    assert!(!dependency_ids_are_approved(
        &["dependency-a"],
        &approved,
        &["dependency-b".into()],
    ));
}

#[test]
fn execution_cache_references_must_match_request_values_exactly() {
    use crate::execution::contract::{DependencyCacheEcosystemV1, DependencyCacheRefV1};

    let cache_ref = DependencyCacheRefV1 {
        ecosystem: DependencyCacheEcosystemV1::Npm,
        task_id: "00000000-0000-4000-8000-000000000002".into(),
        project_id: "00000000-0000-4000-8000-000000000004".into(),
        resolved_integrity: "sha512:fixture-integrity".into(),
        target_arch: "x86_64".into(),
        target_id: "local".into(),
        manifest_sha256: "a".repeat(64),
        size_bytes: 1,
    };
    let requested = crate::runtime_qa::QaDependencyCacheRefV1 {
        dependency_request_id: "dependency-a".into(),
        cache_ref: cache_ref.clone(),
    };
    assert!(cache_refs_match(
        std::slice::from_ref(&cache_ref),
        std::slice::from_ref(&requested)
    ));
    let mut changed = requested;
    changed.cache_ref.size_bytes = 2;
    assert!(!cache_refs_match(
        std::slice::from_ref(&cache_ref),
        &[changed]
    ));
    assert!(!cache_refs_match(
        &[cache_ref.clone(), cache_ref.clone()],
        &[crate::runtime_qa::QaDependencyCacheRefV1 {
            dependency_request_id: "dependency-a".into(),
            cache_ref,
        }],
    ));
}
