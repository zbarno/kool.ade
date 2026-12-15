use super::*;
use crate::core::implementation::{CargoCacheSelection, Implementation};
use crate::execution::contract::DependencyCacheRefV1;
use std::path::Path;

pub(super) struct AutomaticApprovalFixture<'a> {
    pub(super) repository: &'a Path,
    pub(super) task_id: &'a str,
    pub(super) workspace: &'a WorkspaceRef,
    pub(super) resources: ResourceBudgetV1,
    pub(super) state: &'a Implementation,
    pub(super) request_id: &'a str,
    pub(super) prepared: &'a crate::harness::DependencyRequest,
    pub(super) cache_ref: &'a DependencyCacheRefV1,
}

pub(super) fn assert_offline_doctest(session: &ExecutionSession) {
    let result = session
        .run_tool_command(
            "cargo +1.98.1 test --locked --doc",
            Duration::from_secs(300),
        )
        .unwrap();
    assert_eq!(
        result.result.exit_code,
        Some(0),
        "offline rustdoc verification failed: {:?}; stdout: {}\nstderr: {}",
        result.result,
        result.stdout,
        result.stderr
    );
    assert!(
        result.stdout.contains("1 passed"),
        "offline rustdoc verification did not report a successful doctest: {}",
        result.stdout
    );
}

pub(super) fn assert_automatic_restore_reuse(fixture: AutomaticApprovalFixture<'_>) {
    let AutomaticApprovalFixture {
        repository,
        task_id,
        workspace,
        resources,
        state,
        request_id,
        prepared,
        cache_ref,
    } = fixture;
    let mut automatic = prepared.clone();
    automatic.decision = DependencyDecision::AutoAuthorize;
    automatic
        .preparation
        .as_mut()
        .expect("persisted request should have preparation telemetry")
        .authorization_source = Some(crate::harness::DependencyAuthorizationSource::Automatic);
    crate::core::implementation::save_activity(
        repository,
        "planning/tasks/cargo-staged-verification.md",
        &LiveProgress {
            task_uid: Some(task_id.to_owned()),
            dependency_requests: vec![automatic],
            ..Default::default()
        },
    )
    .unwrap();
    let activity = crate::core::implementation::load_activity_for_task(
        repository,
        "planning/tasks/cargo-staged-verification.md",
        Some(task_id),
    )
    .expect("automatic approval fixture should be persisted");
    let automatic = &activity.dependency_requests[0];
    assert_eq!(automatic.decision, DependencyDecision::AutoAuthorize);
    assert_eq!(automatic.status, DependencyRequestStatus::Prepared);
    assert_eq!(
        automatic
            .preparation
            .as_ref()
            .and_then(|preparation| preparation.authorization_source),
        Some(crate::harness::DependencyAuthorizationSource::Automatic)
    );
    assert_eq!(
        automatic
            .preparation
            .as_ref()
            .and_then(|preparation| preparation.status),
        Some(crate::harness::DependencyPreparationStatus::Prepared)
    );

    let session = ExecutionSession::connect_local(
        workspace.clone(),
        repository,
        ExecutionModeV1::Verification,
        RuntimeProfile::Rust,
        resources,
    )
    .unwrap();
    let select = |approved_manifest_sha256| CargoCacheSelection {
        request_id: Some(request_id),
        task_id: Some(task_id),
        approved_manifest_sha256,
    };
    let without_digest = stage_selected_cargo_cache_for_test(
        &session,
        repository,
        state,
        repository,
        workspace,
        select(None),
    )
    .unwrap_err();
    assert!(
        without_digest
            .to_string()
            .contains("lacks task-scoped user authorization"),
        "automatic request without explicit digest approval should fail closed: {without_digest:#}"
    );

    let wrong_digest = if cache_ref.manifest_sha256.starts_with('0') {
        format!("1{}", &cache_ref.manifest_sha256[1..])
    } else {
        format!("0{}", &cache_ref.manifest_sha256[1..])
    };
    let mismatched_digest = stage_selected_cargo_cache_for_test(
        &session,
        repository,
        state,
        repository,
        workspace,
        select(Some(wrong_digest.as_str())),
    )
    .unwrap_err();
    assert!(
        mismatched_digest
            .to_string()
            .contains("does not match the approved digest"),
        "mismatched manifest approval should fail closed: {mismatched_digest:#}"
    );

    stage_selected_cargo_cache_for_test(
        &session,
        repository,
        state,
        repository,
        workspace,
        select(Some(cache_ref.manifest_sha256.as_str())),
    )
    .unwrap();
    assert_offline_doctest(&session);
}
