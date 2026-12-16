use std::{fs, process::Command};

use super::CargoGitSnapshot;

#[path = "private_files_tests/cargo_git_snapshot_identity.rs"]
mod cargo_git_snapshot_identity;

/// Production boundary: Git atomically replaces a private task-clone index;
/// the Docker bind must expose the new tracked-file set to nonroot Cargo.
/// It exercises Git and Cargo package file discovery on a temporary filesystem,
/// without Docker/network. Setup requires local Git and Cargo; no dependencies
/// are fetched or compiled.
#[cfg(unix)]
#[test]
fn cargo_git_snapshot_tracks_replaced_private_index_and_cleans_durably() {
    use std::os::unix::fs::PermissionsExt;

    let root = tempfile::tempdir().unwrap();
    let repo = root.path().join("repo");
    let staging = root.path().join("execution-staging");
    fs::create_dir(&repo).unwrap();
    fs::create_dir(&staging).unwrap();
    let initialized = Command::new("sh")
        .args(["-c", "umask 077; git init -q"])
        .current_dir(&repo)
        .status()
        .unwrap();
    assert!(initialized.success());
    git(&repo, &["config", "user.name", "Synthetic Test"]);
    git(&repo, &["config", "user.email", "test@example.invalid"]);
    fs::write(
        repo.join("Cargo.toml"),
        "[package]\nname='fixture'\nversion='0.1.0'\nedition='2021'\n",
    )
    .unwrap();
    fs::create_dir(repo.join("src")).unwrap();
    fs::write(repo.join("src/lib.rs"), "pub fn tracked() {}\n").unwrap();
    git(&repo, &["add", "Cargo.toml", "src/lib.rs"]);
    git(&repo, &["commit", "-q", "-m", "fixture"]);
    git(&repo, &["pack-refs", "--all", "--prune"]);
    let head = git_output(&repo, &["rev-parse", "HEAD"]);
    let workspace = crate::execution::docker::sandbox::ValidatedWorkspace::inspect(&repo).unwrap();
    assert!(!workspace.git_metadata_readable_to_rootless_user());
    assert_eq!(git_output(&repo, &["rev-parse", "HEAD"]), head);

    // Match a replacement written under umask 077, then lock the Git directory.
    let reset = Command::new("sh")
        .args(["-c", "umask 077; git reset --mixed HEAD"])
        .current_dir(&repo)
        .status()
        .unwrap();
    assert!(reset.success());
    fs::set_permissions(repo.join(".git"), fs::Permissions::from_mode(0o700)).unwrap();
    fs::set_permissions(repo.join(".git/index"), fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(
        fs::metadata(repo.join(".git"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    assert_eq!(
        fs::metadata(repo.join(".git/index"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );

    let execution_id = uuid::Uuid::new_v4().hyphenated().to_string();
    let snapshot = CargoGitSnapshot::plan(&staging, &execution_id).unwrap();
    snapshot.populate(&staging, &workspace).unwrap();
    let mut body = bollard::models::ContainerCreateBody {
        host_config: Some(bollard::models::HostConfig {
            mounts: Some(vec![
                super::bind_mount(&repo.join(".git"), "/workspace/.git", true, false).unwrap(),
            ]),
            ..Default::default()
        }),
        ..Default::default()
    };
    super::replace_git_metadata_mount(&mut body, &snapshot.git_path()).unwrap();
    let mounts = body.host_config.unwrap().mounts.unwrap();
    assert_eq!(mounts.len(), 1);
    assert_eq!(
        mounts[0].source.as_deref(),
        Some(snapshot.git_path().to_str().unwrap())
    );
    assert_eq!(mounts[0].target.as_deref(), Some("/workspace/.git"));
    assert_eq!(mounts[0].read_only, Some(true));
    let listed = git_output_with_git_dir(&repo, &snapshot.git_path(), &["ls-files"]);
    assert_eq!(
        listed.lines().collect::<Vec<_>>(),
        ["Cargo.toml", "src/lib.rs"]
    );
    assert_eq!(
        git_output_with_git_dir(
            &repo,
            &snapshot.git_path(),
            &["rev-parse", "--verify", "HEAD"]
        ),
        head
    );
    let cargo_files = Command::new("cargo")
        .args([
            "package",
            "--list",
            "--manifest-path",
            repo.join("Cargo.toml").to_str().unwrap(),
            "--offline",
            "--allow-dirty",
        ])
        .env("GIT_DIR", snapshot.git_path())
        .env("GIT_WORK_TREE", &repo)
        .output()
        .unwrap();
    assert!(
        cargo_files.status.success(),
        "Cargo package listing failed: {}",
        String::from_utf8_lossy(&cargo_files.stderr)
    );
    let cargo_files = String::from_utf8(cargo_files.stdout).unwrap();
    assert!(cargo_files.lines().any(|path| path.ends_with("Cargo.toml")));
    assert!(cargo_files.lines().any(|path| path.ends_with("src/lib.rs")));
    assert_eq!(git_output(&repo, &["rev-parse", "HEAD"]), head);
    assert!(snapshot.git_path().join("HEAD").is_file());
    assert!(!snapshot.git_path().join("config").exists());
    assert_eq!(
        fs::read_dir(snapshot.git_path().join("objects"))
            .unwrap()
            .count(),
        0
    );
    drop(snapshot);

    // The persistent snapshot refuses reuse until recovery/release cleans it.
    assert!(CargoGitSnapshot::plan(&staging, &execution_id).is_err());
    CargoGitSnapshot::cleanup(&staging, &execution_id).unwrap();
    assert!(!staging.join("cargo-git-index").join(execution_id).exists());
}

/// The lifecycle recovery path must remove an execution-owned partial stage
/// after snapshot population fails. Requires local Git and a temporary
/// filesystem; no Docker or network is needed.
#[cfg(unix)]
#[test]
fn failed_nofollow_index_population_leaves_a_recoverable_partial_stage() {
    let root = tempfile::tempdir().unwrap();
    let repo = root.path().join("repo");
    let staging = root.path().join("execution-staging");
    fs::create_dir(&repo).unwrap();
    fs::create_dir(&staging).unwrap();
    git(&repo, &["init", "-q"]);
    git(&repo, &["config", "user.name", "Synthetic Test"]);
    git(&repo, &["config", "user.email", "test@example.invalid"]);
    fs::write(repo.join("tracked.txt"), "tracked\n").unwrap();
    git(&repo, &["add", "tracked.txt"]);
    git(&repo, &["commit", "-q", "-m", "fixture"]);

    let index = repo.join(".git/index");
    let saved_index = repo.join(".git/index.saved");
    fs::rename(&index, &saved_index).unwrap();
    std::os::unix::fs::symlink(&saved_index, &index).unwrap();
    let workspace = crate::execution::docker::sandbox::ValidatedWorkspace::inspect(&repo).unwrap();
    let execution_id = uuid::Uuid::new_v4().hyphenated().to_string();
    let snapshot = CargoGitSnapshot::plan(&staging, &execution_id).unwrap();
    assert!(snapshot.populate(&staging, &workspace).is_err());
    assert!(snapshot.git_path().is_dir());
    CargoGitSnapshot::cleanup(&staging, &execution_id).unwrap();
    assert!(!staging.join("cargo-git-index").join(execution_id).exists());
}

/// A hostile FIFO at `.git/index` must fail without blocking the start path.
/// This covers the production `O_NONBLOCK` open boundary and partial-stage
/// cleanup; local Git and a temporary filesystem are required, but no Docker.
#[cfg(unix)]
#[test]
fn index_fifo_is_rejected_without_blocking_and_partial_stage_is_cleaned() {
    let root = tempfile::tempdir().unwrap();
    let repo = root.path().join("repo");
    let staging = root.path().join("execution-staging");
    fs::create_dir(&repo).unwrap();
    fs::create_dir(&staging).unwrap();
    git(&repo, &["init", "-q"]);
    git(&repo, &["config", "user.name", "Synthetic Test"]);
    git(&repo, &["config", "user.email", "test@example.invalid"]);
    fs::write(repo.join("tracked.txt"), "tracked\n").unwrap();
    git(&repo, &["add", "tracked.txt"]);
    git(&repo, &["commit", "-q", "-m", "fixture"]);
    fs::remove_file(repo.join(".git/index")).unwrap();
    let fifo = Command::new("mkfifo")
        .arg(repo.join(".git/index"))
        .status()
        .unwrap();
    assert!(fifo.success());

    let workspace = crate::execution::docker::sandbox::ValidatedWorkspace::inspect(&repo).unwrap();
    let execution_id = uuid::Uuid::new_v4().hyphenated().to_string();
    let snapshot = CargoGitSnapshot::plan(&staging, &execution_id).unwrap();
    assert!(snapshot.populate(&staging, &workspace).is_err());
    CargoGitSnapshot::cleanup(&staging, &execution_id).unwrap();
    assert!(!staging.join("cargo-git-index").join(execution_id).exists());
}

/// HEAD and every symbolic-ref component are opened without following links.
/// This exercises the pinned metadata resolver used before container creation;
/// local Git and a temporary filesystem are required, with low setup cost.
#[cfg(unix)]
#[test]
fn symbolic_head_symlink_is_rejected_and_partial_stage_is_cleaned() {
    let root = tempfile::tempdir().unwrap();
    let repo = root.path().join("repo");
    let staging = root.path().join("execution-staging");
    fs::create_dir(&repo).unwrap();
    fs::create_dir(&staging).unwrap();
    git(&repo, &["init", "-q"]);
    git(&repo, &["config", "user.name", "Synthetic Test"]);
    git(&repo, &["config", "user.email", "test@example.invalid"]);
    fs::write(repo.join("tracked.txt"), "tracked\n").unwrap();
    git(&repo, &["add", "tracked.txt"]);
    git(&repo, &["commit", "-q", "-m", "fixture"]);

    let head = repo.join(".git/HEAD");
    let saved_head = repo.join(".git/HEAD.saved");
    fs::rename(&head, &saved_head).unwrap();
    std::os::unix::fs::symlink(&saved_head, &head).unwrap();
    let workspace = crate::execution::docker::sandbox::ValidatedWorkspace::inspect(&repo).unwrap();
    assert!(!workspace.git_metadata_readable_to_rootless_user());
    let execution_id = uuid::Uuid::new_v4().hyphenated().to_string();
    let snapshot = CargoGitSnapshot::plan(&staging, &execution_id).unwrap();
    assert!(snapshot.populate(&staging, &workspace).is_err());
    CargoGitSnapshot::cleanup(&staging, &execution_id).unwrap();
    assert!(!staging.join("cargo-git-index").join(execution_id).exists());

    fs::remove_file(&head).unwrap();
    fs::rename(&saved_head, &head).unwrap();
    let reference = fs::read_to_string(&head)
        .unwrap()
        .trim()
        .strip_prefix("ref: ")
        .unwrap()
        .to_owned();
    let reference_path = repo.join(".git").join(reference);
    let saved_reference = reference_path.with_extension("saved");
    fs::rename(&reference_path, &saved_reference).unwrap();
    std::os::unix::fs::symlink(&saved_reference, &reference_path).unwrap();
    let second_execution_id = uuid::Uuid::new_v4().hyphenated().to_string();
    assert!(!workspace.git_metadata_readable_to_rootless_user());
    let second_snapshot = CargoGitSnapshot::plan(&staging, &second_execution_id).unwrap();
    assert!(second_snapshot.populate(&staging, &workspace).is_err());
    CargoGitSnapshot::cleanup(&staging, &second_execution_id).unwrap();
    assert!(
        !staging
            .join("cargo-git-index")
            .join(second_execution_id)
            .exists()
    );
}

fn git(root: &std::path::Path, args: &[&str]) {
    let status = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?} failed");
}

fn git_output(root: &std::path::Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?} failed");
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

fn git_output_with_git_dir(
    root: &std::path::Path,
    git_dir: &std::path::Path,
    args: &[&str],
) -> String {
    let output = Command::new("git")
        .arg(format!("--git-dir={}", git_dir.display()))
        .arg(format!("--work-tree={}", root.display()))
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?} failed");
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}
