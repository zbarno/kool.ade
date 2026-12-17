use super::*;
use crate::harness::DependencyRequest;
use std::io::{BufRead, Read, Write};
use std::sync::atomic::AtomicUsize;

mod authorization;
mod progress;
pub(super) use authorization::assert_one_shot_authorization_is_not_reused;
pub(super) use progress::latest_request_with_cache_ref;

fn production_cache_snapshot(
    bridge: &crate::harness::resource_bridge::ResourceBridge,
    task_id: &str,
    project_id: &str,
    request: &DependencyRequest,
    session: &ExecutionSession,
) -> Result<crate::harness::resource_bridge::CacheSnapshot, String> {
    let mut stream = std::os::unix::net::UnixStream::connect(bridge.socket_path())
        .map_err(|error| error.to_string())?;
    let target_arch = session
        .cache_target_arch()
        .ok_or("target architecture missing")?;
    let request = crate::harness::resource_bridge::CacheSnapshotRequest {
        action: "cache_snapshot".into(),
        dependency_request_id: request.id.clone(),
        ecosystem: DependencyCacheEcosystemV1::Cargo,
        project_id: project_id.into(),
        target_arch: target_arch.clone(),
        target_id: session.target_id().into(),
    };
    serde_json::to_writer(&mut stream, &request).map_err(|error| error.to_string())?;
    stream.write_all(b"\n").map_err(|error| error.to_string())?;
    let mut reader = std::io::BufReader::new(stream);
    let mut header = Vec::new();
    (&mut reader)
        .take(4 * 1024 * 1024)
        .read_until(b'\n', &mut header)
        .map_err(|error| error.to_string())?;
    let response: crate::harness::resource_bridge::CacheSnapshotResponse =
        serde_json::from_slice(&header).map_err(|error| error.to_string())?;
    if response.status != "snapshot"
        || response.cache_ref.task_id != task_id
        || response.cache_ref.project_id != project_id
        || response.cache_ref.target_id != session.target_id()
        || response.cache_ref.target_arch != target_arch
    {
        return Err("production cache transfer returned a mismatched binding".into());
    }
    let mut archive = vec![0; response.archive_bytes];
    reader
        .read_exact(&mut archive)
        .map_err(|error| error.to_string())?;
    response
        .manifest
        .validate_ref(&response.cache_ref, &archive)
        .map_err(|error| error.to_string())?;
    Ok(crate::harness::resource_bridge::CacheSnapshot {
        cache_ref: response.cache_ref,
        manifest: response.manifest,
        archive,
    })
}

pub(super) struct AutomaticRestoreReuseFixture<'a> {
    pub(super) repository: &'a std::path::Path,
    pub(super) state_root: &'a std::path::Path,
    pub(super) task_id: &'a str,
    pub(super) project_id: &'a str,
    pub(super) session: &'a std::sync::Arc<ExecutionSession>,
    pub(super) resources: &'a ResourceBudgetV1,
    pub(super) need: &'a DependencyNeed,
    pub(super) operations:
        std::sync::Arc<crate::harness::resource_bridge::cargo::SharedPreparationOperations>,
    pub(super) fetches: &'a AtomicUsize,
}

pub(super) fn assert_automatic_restore_reused_after_broker_restart(
    fixture: AutomaticRestoreReuseFixture<'_>,
) {
    let AutomaticRestoreReuseFixture {
        repository,
        state_root,
        task_id,
        project_id,
        session,
        resources,
        need,
        operations,
        fetches,
    } = fixture;
    let (progress, updates) = std::sync::mpsc::channel();
    let bridge = std::sync::Arc::new(
        super::super::super::super::super::broker::start_with_state_root_and_cargo_operations_for_target(
            repository,
            repository,
            Some(task_id),
            progress,
            std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            state_root,
            operations.clone(),
        )
        .unwrap(),
    );
    bridge
        .bind_execution_session(std::sync::Arc::clone(session))
        .unwrap();
    let first_fetch_count = fetches.load(Ordering::Relaxed);
    assert_eq!(
        first_fetch_count, 1,
        "the initial authorized restore performs the one fetch"
    );
    let mut request_need = need.clone();
    request_need.reason = "Fresh manager-approved correction restore".into();
    let automatic = std::thread::scope(|scope| {
        let request = scope.spawn(|| bridge.request_locked_dependency_for_fixture(request_need));
        let reviewing = super::super::super::take_dependency_update(&updates);
        assert_eq!(reviewing.status, DependencyRequestStatus::ManagerReviewing);
        super::super::super::answer(
            &reviewing,
            DependencyDecision::AutoAuthorize,
            None,
            "The exact existing locked Cargo restore is approved by current policy.",
        );
        request.join().unwrap().unwrap()
    });
    assert_eq!(automatic.decision, DependencyDecision::AutoAuthorize);
    assert_eq!(
        fetches.load(Ordering::Relaxed),
        first_fetch_count,
        "the separate Manager approval reuses the local Cargo cache without downloading again"
    );
    let snapshot =
        production_cache_snapshot(&bridge, task_id, project_id, &automatic, session).unwrap();
    let cache_ref = snapshot.cache_ref.clone();
    let prepared_before_stage = bridge
        .dependency_request()
        .expect("broker should retain its prepared request");
    assert_eq!(prepared_before_stage.id, automatic.id);
    assert!(
        prepared_before_stage
            .preparation
            .as_ref()
            .is_some_and(|preparation| preparation.cache_refs.is_empty())
    );
    let changed_source = tempfile::tempdir().unwrap();
    std::fs::write(
        changed_source.path().join("crate.cache"),
        b"changed archive before first stage",
    )
    .unwrap();
    let changed_before_first_stage = crate::harness::resource_bridge::CacheSnapshot::capture(
        changed_source.path(),
        task_id,
        DependencyCacheEcosystemV1::Cargo,
        project_id,
        automatic.need.lockfile_identity.as_deref().unwrap(),
        &session.cache_target_arch().unwrap(),
        session.target_id(),
    )
    .unwrap();
    assert_ne!(changed_before_first_stage.cache_ref, cache_ref);
    assert!(
        crate::harness::execution_security::stage_cache_through_application_bridge(
            std::sync::Arc::clone(session),
            std::sync::Arc::clone(&bridge),
            &automatic.id,
            changed_before_first_stage,
        )
        .is_err(),
        "same-lock changed archive is rejected before the first successful stage"
    );
    crate::harness::execution_security::stage_cache_through_application_bridge(
        std::sync::Arc::clone(session),
        std::sync::Arc::clone(&bridge),
        &automatic.id,
        snapshot,
    )
    .unwrap();
    let prepared_after_stage = latest_request_with_cache_ref(&updates, &automatic.id, &cache_ref);
    assert_eq!(
        prepared_after_stage
            .preparation
            .as_ref()
            .map(|preparation| preparation.cache_refs.as_slice()),
        Some(std::slice::from_ref(&cache_ref))
    );
    assert_eq!(fetches.load(Ordering::Relaxed), first_fetch_count);
    drop(bridge);

    let (progress, _updates) = std::sync::mpsc::channel();
    let second_session = std::sync::Arc::new(
        ExecutionSession::connect_local(
            session.workspace().clone(),
            repository,
            ExecutionModeV1::Implementation,
            crate::execution::docker::images::RuntimeProfile::Rust,
            resources.clone(),
        )
        .unwrap(),
    );
    let restarted = std::sync::Arc::new(
        super::super::super::super::super::broker::start_with_state_root_and_cargo_operations_for_target(
            repository,
            repository,
            Some(task_id),
            progress,
            std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            state_root,
            operations.clone(),
        )
        .unwrap(),
    );
    restarted
        .bind_execution_session(std::sync::Arc::clone(&second_session))
        .unwrap();
    let mut retry_need = need.clone();
    retry_need.reason = "Different free-text reason after broker restart".into();
    let reused = restarted
        .request_locked_dependency_for_fixture(retry_need)
        .unwrap();
    assert_eq!(reused.id, automatic.id);
    assert_eq!(reused.decision, DependencyDecision::AutoAuthorize);
    assert_eq!(
        reused
            .preparation
            .as_ref()
            .and_then(|preparation| preparation.status),
        Some(crate::harness::DependencyPreparationStatus::AlreadyAvailable)
    );
    assert_eq!(
        reused
            .preparation
            .as_ref()
            .map(|preparation| preparation.cache_refs.as_slice()),
        Some(std::slice::from_ref(&cache_ref))
    );
    assert_eq!(fetches.load(Ordering::Relaxed), first_fetch_count);
    let transferred =
        production_cache_snapshot(&restarted, task_id, project_id, &reused, &second_session)
            .unwrap();
    assert_eq!(transferred.cache_ref, cache_ref);

    let changed_source = tempfile::tempdir().unwrap();
    std::fs::write(
        changed_source.path().join("crate.cache"),
        b"changed same-lock archive",
    )
    .unwrap();
    let changed = crate::harness::resource_bridge::CacheSnapshot::capture(
        changed_source.path(),
        task_id,
        DependencyCacheEcosystemV1::Cargo,
        project_id,
        automatic.need.lockfile_identity.as_deref().unwrap(),
        &second_session.cache_target_arch().unwrap(),
        second_session.target_id(),
    )
    .unwrap();
    assert_ne!(changed.cache_ref, cache_ref);
    assert!(
        crate::harness::execution_security::stage_cache_through_application_bridge(
            std::sync::Arc::clone(&second_session),
            std::sync::Arc::clone(&restarted),
            &reused.id,
            changed,
        )
        .is_err(),
        "same-lock content with a changed approved manifest is rejected before staging"
    );

    let stale_transfer = transferred.clone();
    crate::harness::execution_security::stage_cache_through_application_bridge(
        std::sync::Arc::clone(&second_session),
        std::sync::Arc::clone(&restarted),
        &reused.id,
        transferred,
    )
    .unwrap();
    assert_eq!(
        fetches.load(Ordering::Relaxed),
        first_fetch_count,
        "production transfer of the reused receipt performs no package download"
    );
    crate::execution::DependencyCacheSnapshotStore::new(
        crate::persistence::state_root().join("runtime-qa-dependency-caches"),
    )
    .invalidate_cargo_restore(task_id, project_id, &reused.need, true)
    .unwrap();
    let third_session = std::sync::Arc::new(
        ExecutionSession::connect_local(
            session.workspace().clone(),
            repository,
            ExecutionModeV1::Implementation,
            crate::execution::docker::images::RuntimeProfile::Rust,
            resources.clone(),
        )
        .unwrap(),
    );
    assert!(
        crate::harness::execution_security::stage_cache_through_application_bridge(
            third_session,
            std::sync::Arc::clone(&restarted),
            &reused.id,
            stale_transfer,
        )
        .is_err(),
        "a newer durable denial blocks attachment in another execution session"
    );
}
