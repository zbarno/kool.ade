use super::support::CrateFixture;
use crate::{
    core::implementation::{CargoCacheSelection, stage_selected_cargo_cache_for_test},
    execution::{
        contract::{DependencyCacheEcosystemV1, ExecutionModeV1, ResourceBudgetV1, WorkspaceRef},
        docker::images::RuntimeProfile,
        session::ExecutionSession,
    },
    harness::{
        DependencyDecision, DependencyKind, DependencyNeed, DependencyRequestStatus, LiveProgress,
        PackageEcosystem,
    },
};
use std::{
    fs,
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};

mod automatic_approval;
mod negative;
mod reuse;
/// Boundary/invariant: activity selects retained cache; manifest approval gates Docker staging;
/// offline rustdoc proves Cargo resolution; broker restart preserves same-scope automatic receipts
/// and rejects a prior user one-shot. Requires rootless Docker and a pinned image.
/// Unit tests cannot prove broker-session resolution against retained execution snapshots. The
/// fixture creates a synthetic crate and local registry, then stages through the execution session.
/// Requires Linux rootless Docker and the pinned Rust image; setup creates a synthetic crate and
/// local registry, then stages the cache through the implementation session.
#[test]
fn persisted_cargo_activity_stages_retained_cache_into_offline_verification() {
    if !cfg!(target_os = "linux")
        || std::env::var("KOOLADE_DOCKER_BACKEND_INTEGRATION").as_deref() != Ok("1")
    {
        return;
    }

    let workspace = tempfile::Builder::new()
        .prefix("kc-")
        .tempdir_in(std::env::temp_dir())
        .unwrap();
    let repository = workspace.path().join("repository");
    fs::create_dir_all(&repository).unwrap();
    super::super::support::initialize_project(&repository);
    let fixture = CrateFixture::new();
    fixture.write_project(&repository);
    fs::write(
        repository.join("src/lib.rs"),
        "//! Uses the synthetic dependency during offline rustdoc verification.\n//! ```\n//! assert_eq!(koolade_cargo_fixture::answer(), \"restored\");\n//! ```\n",
    )
    .unwrap();
    super::super::support::commit(&repository);

    let task_home = workspace.path().join("task-home");
    let _home = super::super::support::task_home(&task_home);
    let task_repository = super::super::support::create_task_clone(
        &repository,
        &task_home,
        "cargo-staged-verification-e2e",
    );
    let task_id = uuid::Uuid::new_v4().hyphenated().to_string();
    let project_id = uuid::Uuid::new_v4().hyphenated().to_string();
    let source = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(&task_repository)
        .output()
        .unwrap();
    assert!(source.status.success());
    let source_sha = String::from_utf8(source.stdout).unwrap().trim().to_owned();
    let workspace_ref = WorkspaceRef {
        project_id: project_id.clone(),
        task_id: task_id.clone(),
        source_sha,
    };
    let resources = ResourceBudgetV1 {
        cpu_millis: 4_000,
        memory_bytes: 4 * 1024 * 1024 * 1024,
        process_count: 256,
        temporary_disk_bytes: 4 * 1024 * 1024 * 1024,
        output_bytes: 8 * 1024 * 1024,
    };
    let implementation_session = Arc::new(
        ExecutionSession::connect_local(
            workspace_ref.clone(),
            &task_repository,
            ExecutionModeV1::Implementation,
            RuntimeProfile::Rust,
            resources.clone(),
        )
        .unwrap(),
    );

    let state_root = workspace.path().join("app-state");
    fs::create_dir_all(&state_root).unwrap();
    let fetches = Arc::new(AtomicUsize::new(0));
    let fetch_count = Arc::clone(&fetches);
    let fetch_fixture = CrateFixture::new();
    let operations = crate::harness::resource_bridge::cargo::test_preparation_operations(
        move |_worktree, _cargo, cargo_home, remaining| {
            fetch_count.fetch_add(1, Ordering::Relaxed);
            let bytes = fetch_fixture.write_registry_cache(cargo_home);
            anyhow::ensure!(
                bytes <= remaining,
                "synthetic registry exceeds broker quota"
            );
            Ok(bytes)
        },
    );
    let (progress, updates) = std::sync::mpsc::channel();
    let bridge = Arc::new(
        super::super::super::super::broker::start_with_state_root_and_cargo_operations_for_target(
            &task_repository,
            &task_repository,
            Some(&task_id),
            progress,
            Arc::new(AtomicBool::new(false)),
            &state_root,
            operations.clone(),
        )
        .unwrap(),
    );
    bridge
        .bind_execution_session(Arc::clone(&implementation_session))
        .unwrap();
    let identity =
        crate::harness::resource_bridge::cargo_lockfile_identity(&task_repository).unwrap();
    let need = DependencyNeed {
        ecosystem: PackageEcosystem::Cargo,
        package: None,
        version: None,
        source: Some("https://index.crates.io".into()),
        command: "cargo fetch --locked --offline".into(),
        reason: "Restore the task's synthetic checksum-pinned Rust dependency".into(),
        kind: DependencyKind::ExistingRestore,
        // The broker computes and binds the lockfile identity from the worktree.
        lockfile_identity: None,
        introduced_packages: Vec::new(),
    };
    let prepared = std::thread::scope(|scope| {
        let request = scope.spawn(|| bridge.request_locked_dependency_for_fixture(need.clone()));
        let reviewing = super::super::super::take_dependency_update(&updates);
        assert_eq!(
            reviewing.status,
            DependencyRequestStatus::ManagerReviewing,
            "expected the broker to request manager review before user authorization; got {:?}",
            reviewing.status
        );
        super::super::super::answer(
            &reviewing,
            DependencyDecision::RequiresUserAuthorization,
            None,
            "The committed synthetic dependency needs an operator decision.",
        );
        let awaiting_user = super::super::super::take_dependency_update(&updates);
        assert_eq!(awaiting_user.id, reviewing.id);
        assert_eq!(
            awaiting_user.status,
            DependencyRequestStatus::AwaitingUser,
            "expected manager approval to advance the request to user authorization; got {:?}",
            awaiting_user.status
        );
        super::super::super::answer(
            &awaiting_user,
            DependencyDecision::UserAuthorizeForTask,
            Some(crate::harness::DependencyAuthorizationScope::Once),
            "Approve this exact locked dependency restore once for the task.",
        );
        request.join().unwrap().unwrap()
    });
    assert_eq!(
        prepared.status,
        DependencyRequestStatus::Prepared,
        "expected both authorization steps to prepare the dependency; got {:?}",
        prepared.status
    );
    assert_eq!(prepared.decision, DependencyDecision::UserAuthorizeForTask);
    assert_eq!(
        prepared.need.lockfile_identity.as_deref(),
        Some(identity.as_str()),
        "broker should populate the request lockfile identity from the computed lockfile identity"
    );
    assert_eq!(fetches.load(Ordering::Relaxed), 1);
    let target_arch = implementation_session
        .cache_target_arch()
        .expect("Rust image should report a cache architecture");
    let snapshot = bridge
        .cache_snapshot(
            &task_id,
            DependencyCacheEcosystemV1::Cargo,
            &project_id,
            prepared
                .need
                .lockfile_identity
                .as_deref()
                .expect("prepared broker request should retain its computed lockfile identity"),
            &target_arch,
            implementation_session.target_id(),
        )
        .unwrap();
    let cache_ref = snapshot.cache_ref.clone();
    crate::harness::execution_security::stage_cache_through_application_bridge(
        Arc::clone(&implementation_session),
        Arc::clone(&bridge),
        &prepared.id,
        snapshot,
    )
    .unwrap();
    let prepared_with_cache =
        reuse::latest_request_with_cache_ref(&updates, &prepared.id, &cache_ref);
    reuse::assert_one_shot_authorization_is_not_reused(
        &bridge, &need, &prepared, &fetches, &updates,
    );
    reuse::assert_automatic_restore_reused_after_broker_restart(
        reuse::AutomaticRestoreReuseFixture {
            repository: &task_repository,
            state_root: &state_root,
            task_id: &task_id,
            project_id: &project_id,
            session: &implementation_session,
            resources: &resources,
            need: &need,
            operations,
            fetches: &fetches,
        },
    );
    let activity = LiveProgress {
        task_uid: Some(task_id.clone()),
        dependency_requests: vec![prepared_with_cache],
        ..Default::default()
    };
    crate::core::implementation::save_activity(
        &task_repository,
        "planning/tasks/cargo-staged-verification.md",
        &activity,
    )
    .unwrap();
    let persisted = crate::core::implementation::load_activity_for_task(
        &task_repository,
        "planning/tasks/cargo-staged-verification.md",
        Some(&task_id),
    )
    .expect("prepared request should survive activity persistence");
    assert_eq!(persisted.dependency_requests[0].id, prepared.id);
    assert!(
        persisted.dependency_requests[0]
            .preparation
            .as_ref()
            .is_some_and(|preparation| preparation.cache_refs.contains(&cache_ref)),
        "persisted prepared request should retain its broker cache binding"
    );
    drop(bridge);
    drop(implementation_session);

    let state = negative::implementation_state(&task_repository, &task_id, &project_id);
    let verification_session = ExecutionSession::connect_local(
        workspace_ref.clone(),
        &task_repository,
        ExecutionModeV1::Verification,
        RuntimeProfile::Rust,
        resources.clone(),
    )
    .unwrap();
    negative::assert_rejected_activity_variants(
        &task_repository,
        "planning/tasks/cargo-staged-verification.md",
        &task_id,
        &persisted.dependency_requests[0],
        &verification_session,
        &state,
        &workspace_ref,
    );
    negative::restore_activity(
        &task_repository,
        "planning/tasks/cargo-staged-verification.md",
        &task_id,
        persisted.dependency_requests.clone(),
    );
    stage_selected_cargo_cache_for_test(
        &verification_session,
        &task_repository,
        &state,
        &task_repository,
        &workspace_ref,
        CargoCacheSelection {
            request_id: Some(&prepared.id),
            task_id: Some(&task_id),
            approved_manifest_sha256: None,
        },
    )
    .unwrap();
    automatic_approval::assert_offline_doctest(&verification_session);
    drop(verification_session);

    automatic_approval::assert_automatic_restore_reuse(
        automatic_approval::AutomaticApprovalFixture {
            repository: &task_repository,
            task_id: &task_id,
            workspace: &workspace_ref,
            resources,
            state: &state,
            request_id: &prepared.id,
            prepared: &persisted.dependency_requests[0],
            cache_ref: &cache_ref,
        },
    );
}
