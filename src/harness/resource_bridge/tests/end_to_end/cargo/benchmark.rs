//! Opt-in comparison for the separate compiled Cargo cache change.
//! Boundary/invariant: committed HEAD is archived without `.git`, assigned to a production task
//! clone, and its exact Cargo.lock cache is authorized, verified, and staged before each offline
//! Docker run. Unit tests cannot prove task clone mounts, broker staging, or container reuse.
//! Requires Linux rootless Docker, the pinned Rust image, and all locked crates plus sparse index
//! entries in the approved local Cargo registry cache; the cold compile has high setup cost.
//! Enable with `KOOLADE_CARGO_CACHE_BENCHMARK=1` and
//! `KOOLADE_DOCKER_BACKEND_INTEGRATION=1`. Add `KOOLADE_CARGO_CACHE_FAILURE_PROBE=1` to run a
//! cold failing test followed by a same-size correction and unchanged warm retry. Cargo network
//! fetches are denied on cache misses.

use super::super::support::{create_task_clone, task_home};
mod cache;
mod scenario;
mod support;
use crate::{
    execution::{
        contract::{ExecutionModeV1, ResourceBudgetV1, WorkspaceRef},
        docker::images::RuntimeProfile,
        session::ExecutionSession,
    },
    harness::{
        DependencyAuthorizationScope, DependencyDecision, DependencyKind, DependencyNeed,
        DependencyRequestStatus, PackageEcosystem,
    },
};
use cache::{approved_registry_cache, seed_exact_registry_cache};
use std::{
    fs,
    path::Path,
    process::Command,
    sync::{Arc, atomic::AtomicBool},
    time::{Duration, Instant},
};
use support::{durable_docker_usage, git, git_output};

const MARKERS: [&str; 3] = ["focused_probe_a", "focused_probe_a", "focused_probe_b"];
const TEST_COMMAND: &str = "cargo test --locked --offline --lib cargo_cache_benchmark_probe";

#[test]
fn opt_in_rootless_cargo_compiled_cache_benchmark() {
    if !cfg!(target_os = "linux")
        || std::env::var("KOOLADE_CARGO_CACHE_BENCHMARK").as_deref() != Ok("1")
        || std::env::var("KOOLADE_DOCKER_BACKEND_INTEGRATION").as_deref() != Ok("1")
    {
        return;
    }
    let failure_probe = std::env::var("KOOLADE_CARGO_CACHE_FAILURE_PROBE").as_deref() == Ok("1");

    let root = tempfile::Builder::new()
        .prefix("koolade-cargo-cache-bench-")
        .tempdir_in(std::env::temp_dir())
        .unwrap();
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    assert!(
        !root.path().starts_with(manifest),
        "benchmark tempdir must be independent of the source checkout"
    );
    let archive_repo = root.path().join("archive");
    fs::create_dir_all(&archive_repo).unwrap();
    let archive = Command::new("git")
        .args(["archive", "--format=tar", "HEAD"])
        .current_dir(manifest)
        .output()
        .expect("git archive should run");
    assert!(
        archive.status.success(),
        "git archive failed: {}",
        String::from_utf8_lossy(&archive.stderr)
    );
    tar::Archive::new(archive.stdout.as_slice())
        .unpack(&archive_repo)
        .expect("committed HEAD archive should unpack");
    git(&archive_repo, &["init", "--quiet"]);
    git(&archive_repo, &["config", "user.name", "Synthetic Test"]);
    git(
        &archive_repo,
        &["config", "user.email", "test@example.invalid"],
    );
    git(&archive_repo, &["add", "-A"]);
    git(
        &archive_repo,
        &["commit", "--quiet", "-m", "benchmark fixture snapshot"],
    );

    let task_home_path = root.path().join("task-home");
    let _task_home = task_home(&task_home_path);
    let task_repo = create_task_clone(&archive_repo, &task_home_path, "cargo-cache-benchmark");
    let library = task_repo.join("src/lib.rs");
    let source = fs::read_to_string(&library).expect("repository library source should exist");
    let probe = scenario::probe_source(MARKERS[0], failure_probe);
    fs::write(&library, format!("{source}{probe}")).unwrap();

    let task_id = uuid::Uuid::new_v4().hyphenated().to_string();
    let project_id = uuid::Uuid::new_v4().hyphenated().to_string();
    let workspace = WorkspaceRef {
        project_id: project_id.clone(),
        task_id: task_id.clone(),
        source_sha: git_output(&task_repo, &["rev-parse", "HEAD"]),
    };
    // Keep the standard 4 GiB / 4 GiB / 8 MiB defaults so connect_local applies the
    // existing KOOLADE_LOCAL_RUST_BUILD_* environment overrides, including allowed swap.
    let resources = ResourceBudgetV1::default();
    let state_root = root.path().join("app-state");
    let broker_cargo_home = state_root.join("package-caches/cargo");
    let source_registry = approved_registry_cache();
    let lockfile = fs::read_to_string(task_repo.join("Cargo.lock")).unwrap();
    let packages =
        crate::harness::resource_bridge::cargo::package_identities_from_contents(&lockfile)
            .expect("parse the exact crates.io packages from Cargo.lock");
    fs::create_dir_all(&state_root).unwrap();
    seed_exact_registry_cache(&source_registry, &broker_cargo_home, &packages)
        .expect("preseed only locked crate archives and their sparse index entries");
    let operations = crate::harness::resource_bridge::cargo::test_preparation_operations(
        |_worktree, _cargo, _cargo_home, _remaining| {
            anyhow::bail!("network fetch is denied; approved lockfile cache is incomplete")
        },
    );

    let lockfile_identity =
        crate::harness::resource_bridge::cargo_lockfile_identity(&task_repo).unwrap();
    let mut elapsed = Vec::new();
    let mut dependency_counts = None;
    for (attempt, marker) in MARKERS.iter().enumerate() {
        let attempt_start = Instant::now();
        if failure_probe && attempt == 1 {
            let text = fs::read_to_string(&library).unwrap();
            assert!(text.contains("assert_eq!(2 + 2, 5)"));
            fs::write(
                &library,
                text.replace("assert_eq!(2 + 2, 5)", "assert_eq!(2 + 2, 4)"),
            )
            .unwrap();
        } else if !failure_probe && attempt == 2 {
            let mut text = fs::read_to_string(&library).unwrap();
            assert_eq!(MARKERS[1].len(), marker.len());
            assert!(text.contains(MARKERS[1]));
            text = text.replacen(MARKERS[1], marker, 1);
            fs::write(&library, text).unwrap();
        }

        let session = Arc::new(
            ExecutionSession::connect_local(
                workspace.clone(),
                &task_repo,
                ExecutionModeV1::Implementation,
                RuntimeProfile::Rust,
                resources.clone(),
            )
            .expect("create fresh Docker session"),
        );
        let (progress, updates) = std::sync::mpsc::channel();
        let bridge = super::super::super::super::broker::start_with_state_root_and_cargo_operations_for_target(
            &task_repo,
            &task_repo,
            Some(&task_id),
            progress,
            Arc::new(AtomicBool::new(false)),
            &state_root,
            operations.clone(),
        )
        .expect("start production Cargo restore broker");
        bridge
            .bind_execution_session(Arc::clone(&session))
            .expect("bind fresh session");

        // The production broker computes the identity, asks for manager approval, then requires
        // a separate task-scoped user approval before staging the cache into this session.
        let need = DependencyNeed {
            ecosystem: PackageEcosystem::Cargo,
            package: None,
            version: None,
            source: Some("https://index.crates.io".into()),
            command: TEST_COMMAND.into(),
            reason: "Restore only the approved local cache for this task lockfile".into(),
            kind: DependencyKind::ExistingRestore,
            lockfile_identity: None,
            introduced_packages: Vec::new(),
        };
        let prepared = std::thread::scope(|scope| {
            let request = scope.spawn(|| bridge.request_locked_dependency(need));
            let reviewing = super::super::super::take_dependency_update(&updates);
            assert_eq!(reviewing.status, DependencyRequestStatus::ManagerReviewing);
            super::super::super::answer(
                &reviewing,
                DependencyDecision::RequiresUserAuthorization,
                None,
                "Manager approves reviewing the exact existing Cargo lockfile restore.",
            );
            let awaiting_user = super::super::super::take_dependency_update(&updates);
            assert_eq!(awaiting_user.id, reviewing.id);
            assert_eq!(awaiting_user.status, DependencyRequestStatus::AwaitingUser);
            super::super::super::answer(
                &awaiting_user,
                DependencyDecision::UserAuthorizeForTask,
                Some(DependencyAuthorizationScope::Once),
                "Approve this exact locked cache restore once for the task.",
            );
            request.join().unwrap().unwrap()
        });
        assert_eq!(prepared.status, DependencyRequestStatus::Prepared);
        assert_eq!(prepared.decision, DependencyDecision::UserAuthorizeForTask);
        assert_eq!(
            prepared.need.lockfile_identity.as_deref(),
            Some(lockfile_identity.as_str())
        );
        let telemetry = prepared.preparation.expect("Cargo preparation telemetry");
        assert_eq!(
            telemetry.packages_downloaded, 0,
            "network fetches are forbidden"
        );
        assert_eq!(telemetry.cache_hits, telemetry.package_count);
        if let Some(previous) = dependency_counts {
            assert_eq!((telemetry.package_count, telemetry.cache_hits), previous);
        } else {
            dependency_counts = Some((telemetry.package_count, telemetry.cache_hits));
        }

        let command_start = Instant::now();
        let output = session
            .run_tool_command(TEST_COMMAND, Duration::from_secs(1_200))
            .expect("run focused offline Cargo test in Docker");
        let command_wall = command_start.elapsed();
        let should_fail = failure_probe && attempt == 0;
        let expected_marker = if failure_probe { MARKERS[0] } else { *marker };
        scenario::assert_test_result(&output, expected_marker, should_fail);
        let compile_lines = output
            .stderr
            .lines()
            .filter(|line| line.trim_start().starts_with("Compiling "))
            .collect::<Vec<_>>();
        let compiling = compile_lines.len();
        let dependencies = compile_lines
            .iter()
            .filter(|line| {
                line.split_whitespace()
                    .nth(1)
                    .is_some_and(|package| package != env!("CARGO_PKG_NAME"))
            })
            .count();
        if attempt == 0 {
            assert!(dependencies > 0, "cold attempt must compile dependencies");
        } else {
            assert_eq!(dependencies, 0, "warm attempt must compile no dependencies");
            let expected_compiles =
                usize::from((failure_probe && attempt == 1) || (!failure_probe && attempt == 2));
            assert_eq!(
                compiling, expected_compiles,
                "warm attempt compilation count must match unchanged/edited expectation"
            );
        }

        let usage = durable_docker_usage(&task_id, &output.result.execution_id);
        eprintln!(
            "cargo-cache-bench attempt={} wall_with_setup_ms={} command_wall_ms={} compiling={} dependencies={} registry_hits={}/{} docker_usage={usage:?}",
            attempt + 1,
            attempt_start.elapsed().as_millis(),
            command_wall.as_millis(),
            compiling,
            dependencies,
            telemetry.cache_hits,
            telemetry.package_count,
        );
        elapsed.push(command_wall);
        drop(bridge);
        drop(session);
    }

    if !failure_probe {
        eprintln!(
            "cargo-cache-bench unchanged_ratio={:.3} edited_ratio={:.3} lockfile_cache={dependency_counts:?}",
            elapsed[1].as_secs_f64() / elapsed[0].as_secs_f64(),
            elapsed[2].as_secs_f64() / elapsed[0].as_secs_f64()
        );
    }
    assert!(task_repo.join("Cargo.lock").is_file());
    assert_eq!(
        git_output(&task_repo, &["status", "--porcelain"])
            .lines()
            .count(),
        1,
        "only the injected focused test in src/lib.rs may dirty the task clone"
    );
}
