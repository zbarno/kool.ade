use std::{fs, process::Command, sync::Arc};

use crate::execution::{
    backend::ExecutionBackend,
    contract::{EventPageRequestV1, ExecutionEventKindV1, ExecutionModeV1},
    docker::{
        backend::{DockerExecutionBackend, OwnedTaskWorkspaceResolver},
        engine::{DockerEndpoint, HostPlatform},
        images::{ImageLock, RuntimeProfile},
    },
    policy::ExecutionPolicyV1,
};

use super::cargo_artifacts::{MAX_DIAGNOSTIC_BYTES, bounded_synthetic_output};
use super::support::{
    Fixture, OPT_IN, container_cleanup, container_id, native_docker_arch, now_unix_ms,
    prepare_and_start, workspace,
};

const CARGO_TEST: &str = "cargo +1.98.1 test --locked --offline --lib";

/// Production boundary: a private task clone -> app-owned resolver -> durable
/// synthetic Git mount -> locked Rust Cargo image -> the actual build.rs and
/// src/build_identity/git.rs. Unit tests cannot prove Cargo file discovery and
/// fail-closed identity behavior through the container mount. Synthetic metadata
/// must not certify a clean tree, so build identity stays unknown. Requires
/// opt-in Linux rootless Docker, the locked Rust image, and local Git; two tiny
/// Cargo runs have moderate setup.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn app_owned_rootless_cargo_uses_private_metadata_and_unknown_identity() {
    if std::env::var(OPT_IN).ok().as_deref() != Some("1") {
        eprintln!("skipping private Cargo build identity integration; set {OPT_IN}=1 to opt in");
        return;
    }
    if !cfg!(target_os = "linux") {
        panic!("{OPT_IN}=1 requires native Linux rootless Docker");
    }

    let fixture = Fixture::new();
    let mut task = workspace();
    let clone = fixture.task_clone(&task);
    write_fixture(&clone);
    let head = initialize_private_git(&clone);
    task.source_sha = head.clone();
    assert_eq!(mode(&clone.join(".git")), 0o700);
    assert_eq!(mode(&clone.join(".git/index")), 0o600);
    let resolver = Arc::new(
        OwnedTaskWorkspaceResolver::new(&fixture.projects_root(), task.clone(), &clone)
            .expect("private task clone should be registered"),
    );
    let endpoint = DockerEndpoint::from_process_environment(HostPlatform::Linux)
        .expect("opted-in test requires a supported local Docker Engine");
    let engine =
        DockerExecutionBackend::connect(endpoint, resolver, uuid::Uuid::new_v4().to_string())
            .expect("connect to local Docker Engine");
    let docker = engine.docker.info().await.expect("Docker Engine info");
    assert!(
        docker
            .security_options
            .unwrap_or_default()
            .iter()
            .any(|option| option.contains("name=rootless")),
        "this test requires rootless Docker"
    );
    run_cargo(&engine, &task, "unknown", 1).await;
    fs::write(
        clone.join("src/lib.rs"),
        "pub const BUILD_COMMIT: &str = env!(\"KOOLADE_BUILD_COMMIT\");\n#[test]\nfn build_identity_is_unknown_for_dirty_source() { assert_eq!(BUILD_COMMIT, \"unknown\"); }\n#[test]\nfn synthetic_metadata_remains_read_only_and_minimal() { assert!(std::fs::OpenOptions::new().write(true).open(\".git/index\").is_err()); assert!(!std::path::Path::new(\".git/config\").exists()); assert_eq!(std::fs::read_dir(\".git/objects\").unwrap().count(), 0); }\n",
    )
    .unwrap();
    run_cargo(&engine, &task, "unknown", 2).await;
}

fn write_fixture(clone: &std::path::Path) {
    fs::create_dir_all(clone.join("src/build_identity")).unwrap();
    fs::write(
        clone.join("Cargo.toml"),
        "[package]\nname = \"private-build-identity-fixture\"\nversion = \"0.1.0\"\nedition = \"2024\"\nbuild = \"build.rs\"\n",
    )
    .unwrap();
    fs::write(clone.join("Cargo.lock"), "version = 4\n\n[[package]]\nname = \"private-build-identity-fixture\"\nversion = \"0.1.0\"\n").unwrap();
    let actual_build_rs = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/build.rs"));
    let instrumented_build_rs = actual_build_rs.replace(
        "println!(\"cargo:rustc-env=KOOLADE_BUILD_COMMIT={commit}\");",
        "println!(\"cargo:warning=observed-build-commit={commit}\");\n    println!(\"cargo:rustc-env=KOOLADE_BUILD_COMMIT={commit}\");",
    );
    assert_ne!(
        instrumented_build_rs, actual_build_rs,
        "test must instrument the actual build script"
    );
    fs::write(clone.join("build.rs"), instrumented_build_rs).unwrap();
    fs::write(
        clone.join("src/build_identity/git.rs"),
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/src/build_identity/git.rs"
        )),
    )
    .unwrap();
    fs::write(
        clone.join("src/lib.rs"),
        "pub const BUILD_COMMIT: &str = env!(\"KOOLADE_BUILD_COMMIT\");\n#[test]\nfn build_identity_is_unknown_for_private_synthetic_git() { assert_eq!(BUILD_COMMIT, \"unknown\"); }\n#[test]\nfn synthetic_metadata_remains_read_only_and_minimal() { assert!(std::fs::OpenOptions::new().write(true).open(\".git/index\").is_err()); assert!(!std::path::Path::new(\".git/config\").exists()); assert_eq!(std::fs::read_dir(\".git/objects\").unwrap().count(), 0); }\n",
    )
    .unwrap();
}

fn initialize_private_git(clone: &std::path::Path) -> String {
    fs::remove_dir_all(clone.join(".git")).unwrap();
    let script = "set -eu; umask 077; mkdir .git; git init --quiet --initial-branch=main; git config user.name 'Synthetic Fixture'; git config user.email 'fixture@example.invalid'; git add --all; git commit --quiet -m fixture; git reset --mixed HEAD";
    let initialized = Command::new("sh")
        .args(["-c", script])
        .current_dir(clone)
        .status()
        .expect("local Git is required for this fixture");
    assert!(initialized.success(), "create the private Git fixture");
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(clone.join(".git"), fs::Permissions::from_mode(0o700)).unwrap();
    fs::set_permissions(clone.join(".git/index"), fs::Permissions::from_mode(0o600)).unwrap();
    let output = Command::new("git")
        .args(["-C", clone.to_str().unwrap(), "rev-parse", "HEAD"])
        .output()
        .unwrap();
    assert!(output.status.success());
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

fn mode(path: &std::path::Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

async fn run_cargo(
    engine: &crate::execution::docker::backend::DockerExecutionBackend,
    task: &crate::execution::contract::WorkspaceRef,
    expected_identity: &str,
    sequence: u64,
) {
    let mut request = super::support::request(task.clone(), CARGO_TEST);
    request.image_digest = ImageLock::bundled()
        .unwrap()
        .select(RuntimeProfile::Rust, native_docker_arch())
        .unwrap()
        .digest;
    request.resource_budget.memory_bytes = 4 * 1024 * 1024 * 1024;
    request.resource_budget.temporary_disk_bytes = 4 * 1024 * 1024 * 1024;
    request.deadline_unix_ms = now_unix_ms() + 300_000;
    request.request_sequence = sequence;
    request.policy = ExecutionPolicyV1::for_mode(
        ExecutionModeV1::Implementation,
        request.resource_budget.clone(),
        Default::default(),
    )
    .unwrap()
    .without_scoped_workspace_write();
    let _cleanup = container_cleanup(&request);
    let (_, handle) = prepare_and_start(engine, &request).await;
    let container = container_id(engine, &handle);
    let inspected = engine
        .docker
        .inspect_container(&container, None)
        .await
        .expect("inspect rootless Cargo container");
    let mounts = inspected.mounts.unwrap_or_default();
    let git_mount = mounts
        .into_iter()
        .find(|mount| mount.destination.as_deref() == Some("/workspace/.git"))
        .expect("synthetic Git metadata mount");
    assert_eq!(
        git_mount.rw,
        Some(false),
        "Git metadata must stay read-only"
    );
    engine
        .exec(&handle, &request)
        .await
        .expect("Cargo identity test");
    let result = engine
        .collect_artifacts(&handle)
        .await
        .expect("collect Cargo test result");
    let events = engine
        .events(&handle, EventPageRequestV1::new(0, 256).unwrap())
        .await
        .unwrap();
    let transcript = events
        .iter()
        .filter_map(|event| match &event.event {
            ExecutionEventKindV1::Stdout { chunk } | ExecutionEventKindV1::Stderr { chunk } => {
                Some(chunk.as_str())
            }
            _ => None,
        })
        .collect::<String>();
    let diagnostic = bounded_synthetic_output(&transcript, MAX_DIAGNOSTIC_BYTES);
    assert_eq!(
        result.exit_code,
        Some(0),
        "synthetic Cargo fixture failed with exit {:?}; bounded fixture transcript:\n{diagnostic}",
        result.exit_code,
    );
    assert!(
        transcript.contains("2 passed"),
        "Cargo did not run the identity and mount protection assertions; bounded fixture transcript:\n{diagnostic}"
    );
    assert!(
        transcript.contains(&format!("observed-build-commit={expected_identity}")),
        "synthetic metadata must not report a clean build identity; bounded fixture transcript:\n{diagnostic}"
    );
    engine.release(&handle).await.unwrap();
}
