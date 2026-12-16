use super::{legacy_ambiguous_test_receipt, qa_state_allows_legacy_test_retry};
use crate::project_runtime::{
    AppSurface, AppTargetV1, RuntimeOperation, RuntimeReceiptState, RuntimeReceiptV1,
    TargetCapabilityState,
};

fn target() -> AppTargetV1 {
    AppTargetV1 {
        target_id: "web".into(),
        owning_task_id: "task-1".into(),
        repository_id: "repo".into(),
        app_surface: AppSurface::Web,
        project_relative_root: "apps/web".into(),
        build_recipe_ref: Some("build-v1".into()),
        test_recipe_refs: vec!["test-v1".into()],
        start_recipe_ref: Some("start-v1".into()),
        readiness_probe_ref: Some("ready-v1".into()),
        artifact_spec_ref: None,
        fixture_ref: None,
        required_dependencies: Vec::new(),
        supported_driver_ids: Vec::new(),
        port_needs: Vec::new(),
        environment_policy_ref: "default".into(),
        capability_state: TargetCapabilityState::ReadyButUntested,
    }
}

fn receipt(
    operation: RuntimeOperation,
    recipe_id: &str,
    state: RuntimeReceiptState,
    observed_at_unix_ms: u64,
) -> RuntimeReceiptV1 {
    RuntimeReceiptV1 {
        schema_version: 1,
        receipt_id: uuid::Uuid::new_v4().hyphenated().to_string(),
        operation,
        task_id: "task-1".into(),
        target_id: "web".into(),
        source_sha: "a".repeat(40),
        recipe_id: Some(recipe_id.into()),
        state,
        exit_code: (state == RuntimeReceiptState::Passed).then_some(0),
        artifact_hashes: Default::default(),
        prepared_dependency_ids: Vec::new(),
        log_reference: None,
        observed_at_unix_ms,
    }
}

#[test]
fn legacy_test_retry_accepts_the_real_single_attempt_running_then_failed_receipts() {
    let target = target();
    let source_sha = "a".repeat(40);
    let build = receipt(
        RuntimeOperation::Build,
        "build-v1",
        RuntimeReceiptState::Passed,
        10,
    );
    let original_claim = receipt(
        RuntimeOperation::Test,
        "test-v1",
        RuntimeReceiptState::Running,
        19,
    );
    let mut failed = receipt(
        RuntimeOperation::Test,
        "test-v1",
        RuntimeReceiptState::Failed,
        20,
    );
    failed.exit_code = None;
    assert_eq!(
        legacy_ambiguous_test_receipt(
            &target,
            &[build.clone(), original_claim.clone(), failed.clone()],
            &source_sha,
        )
        .map(|receipt| receipt.receipt_id.as_str()),
        Some(failed.receipt_id.as_str())
    );

    assert!(
        legacy_ambiguous_test_receipt(&target, &[build.clone(), failed.clone()], &"b".repeat(40))
            .is_none()
    );
    let mut with_exit = failed.clone();
    with_exit.exit_code = Some(1);
    assert!(
        legacy_ambiguous_test_receipt(&target, &[build.clone(), with_exit], &source_sha).is_none()
    );
    let mut with_log = failed.clone();
    with_log.log_reference = Some("execution-record".into());
    assert!(
        legacy_ambiguous_test_receipt(&target, &[build.clone(), with_log], &source_sha).is_none()
    );

    let mut retry_claim = receipt(
        RuntimeOperation::Test,
        "test-v1",
        RuntimeReceiptState::Running,
        30,
    );
    assert!(
        legacy_ambiguous_test_receipt(
            &target,
            &[
                build.clone(),
                original_claim.clone(),
                failed.clone(),
                retry_claim.clone()
            ],
            &source_sha,
        )
        .is_none()
    );
    retry_claim.observed_at_unix_ms = 30;
    let mut retry_failure = failed.clone();
    retry_failure.receipt_id = uuid::Uuid::new_v4().hyphenated().to_string();
    retry_failure.observed_at_unix_ms = 31;
    assert!(
        legacy_ambiguous_test_receipt(
            &target,
            &[
                build.clone(),
                original_claim,
                failed.clone(),
                retry_claim,
                retry_failure
            ],
            &source_sha,
        )
        .is_none()
    );

    let mut another_target = target.clone();
    another_target.target_id = "other-target".into();
    assert!(
        legacy_ambiguous_test_receipt(
            &another_target,
            &[build.clone(), failed.clone()],
            &source_sha
        )
        .is_none()
    );
    let mut multiple_tests = target.clone();
    multiple_tests.test_recipe_refs.push("test-v2".into());
    assert!(
        legacy_ambiguous_test_receipt(
            &multiple_tests,
            &[build.clone(), failed.clone()],
            &source_sha
        )
        .is_none()
    );
    let mut failed_build = build;
    failed_build.state = RuntimeReceiptState::Failed;
    failed_build.exit_code = Some(1);
    assert!(legacy_ambiguous_test_receipt(&target, &[failed_build, failed], &source_sha).is_none());
}

#[test]
fn legacy_test_retry_requires_blocked_qa_without_a_saved_request() {
    let state = |status, request| crate::core::lifecycle::QaExecutionStateV1 {
        schema_version: 1,
        status,
        request,
        request_task_revision: None,
        dispatch_task_revision: None,
        scenario_feedback: None,
        scenario_observations: None,
        blocked_reason: Some("prelaunch failure".into()),
        result_sha256: None,
        evidence_manifest_sha256: None,
        reviewer_execution_id: None,
        reviewer_session_id: None,
        applicability: None,
    };
    assert!(qa_state_allows_legacy_test_retry(Some(&state(
        crate::core::lifecycle::QaExecutionStatusV1::Blocked,
        None,
    ))));
    assert!(!qa_state_allows_legacy_test_retry(Some(&state(
        crate::core::lifecycle::QaExecutionStatusV1::Pending,
        None,
    ))));
    let request = crate::runtime_qa::QaRunRequestV1 {
        schema_version: 1,
        mode: Default::default(),
        runtime_image_digest: None,
        runtime_image_profile: None,
        qa_run_id: "11111111-1111-4111-8111-111111111111".into(),
        parent_task_uid: "22222222-2222-4222-8222-222222222222".into(),
        target_id: None,
        planning_item_uid: None,
        feature_uid: "33333333-3333-4333-8333-333333333333".into(),
        code_head_sha: "a".repeat(40),
        build_artifact_sha256: "b".repeat(64),
        complete_diff_hash: "c".repeat(64),
        review_subject_sha256: "d".repeat(64),
        approved_spec_hash: "e".repeat(64),
        requirement_ids: Vec::new(),
        acceptance_criteria: Vec::new(),
        relevant_platforms: Vec::new(),
        startup_recipe_ref: "start-v1".into(),
        startup_recipe_sha256: "f".repeat(64),
        execution_session_id: "44444444-4444-4444-8444-444444444444".into(),
        driver_profile_version: "fixture-driver/v1".into(),
        test_data_fixture_ref: None,
        dependency_cache_refs: Vec::new(),
        bounded_limits: crate::runtime_qa::QaBoundedLimitsV1 {
            max_scenarios: 1,
            max_actions_per_scenario: 1,
            max_total_actions: 1,
            timeout_seconds: 1,
            max_evidence_bytes: 1,
            max_screenshots: 1,
        },
        author_run_id: "55555555-5555-4555-8555-555555555555".into(),
        author_session_id: "66666666-6666-4666-8666-666666666666".into(),
        workflow_subject: None,
    };
    assert!(!qa_state_allows_legacy_test_retry(Some(&state(
        crate::core::lifecycle::QaExecutionStatusV1::Blocked,
        Some(request),
    ))));
    assert!(!qa_state_allows_legacy_test_retry(None));
}
