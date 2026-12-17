use std::{fs, process::Command};

/// Production dispatch boundary: a readable index and ref do not prove that
/// a newly written commit object is readable, so inspection still snapshots.
/// Pure selection logic; no Git, Docker, or build dependency.
#[test]
fn readable_metadata_does_not_skip_inspection_snapshot() {
    assert!(!super::skip_snapshot_for_readable_metadata(
        true,
        || panic!("inspection must not probe")
    ));
    assert!(super::skip_snapshot_for_readable_metadata(false, || true));
    assert!(!super::skip_snapshot_for_readable_metadata(false, || false));
}

/// Production selection boundary: repositories readable to the mapped
/// container user must keep their original refs and objects mount. Requires
/// local Git and a temporary filesystem; no Docker or build is needed.
#[test]
fn readable_git_metadata_keeps_original_head_identity_available() {
    use std::os::unix::fs::PermissionsExt;

    let root = tempfile::tempdir().unwrap();
    let repo = root.path().join("repo");
    fs::create_dir(&repo).unwrap();
    let initialized = Command::new("sh")
        .args(["-c", "umask 022; git init -q"])
        .current_dir(&repo)
        .status()
        .unwrap();
    assert!(initialized.success());
    git(&repo, &["config", "user.name", "Synthetic Test"]);
    git(&repo, &["config", "user.email", "test@example.invalid"]);
    fs::write(repo.join("tracked.txt"), "tracked\n").unwrap();
    git(&repo, &["add", "tracked.txt"]);
    git(&repo, &["commit", "-q", "-m", "fixture"]);
    set_public_git_modes(&repo.join(".git"));
    fs::set_permissions(repo.join(".git/objects"), fs::Permissions::from_mode(0o700)).unwrap();

    let workspace = crate::execution::docker::sandbox::ValidatedWorkspace::inspect(&repo).unwrap();
    assert!(workspace.git_metadata_readable_to_rootless_user());
    assert!(!super::skip_snapshot_for_readable_metadata(true, || {
        workspace.git_metadata_readable_to_rootless_user()
    }));
    let head = git_output(&repo, &["rev-parse", "--verify", "HEAD"]);
    assert_eq!(head.len(), 40);
}

fn set_public_git_modes(path: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;

    let metadata = fs::symlink_metadata(path).unwrap();
    assert!(!metadata.file_type().is_symlink());
    if metadata.is_dir() {
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
        for entry in fs::read_dir(path).unwrap() {
            set_public_git_modes(&entry.unwrap().path());
        }
    } else {
        assert!(metadata.is_file());
        fs::set_permissions(path, fs::Permissions::from_mode(0o644)).unwrap();
    }
}

fn git(root: &std::path::Path, args: &[&str]) {
    let status = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_COUNT", "2")
        .env("GIT_CONFIG_KEY_0", "gc.auto")
        .env("GIT_CONFIG_VALUE_0", "0")
        .env("GIT_CONFIG_KEY_1", "maintenance.auto")
        .env("GIT_CONFIG_VALUE_1", "false")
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
        .env("GIT_CONFIG_COUNT", "2")
        .env("GIT_CONFIG_KEY_0", "gc.auto")
        .env("GIT_CONFIG_VALUE_0", "0")
        .env("GIT_CONFIG_KEY_1", "maintenance.auto")
        .env("GIT_CONFIG_VALUE_1", "false")
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?} failed");
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

/// Selection must reject multiply-linked Git metadata instead of exposing a
/// host path through a read-only bind. Requires local Git and hardlink support;
/// no Docker or build is needed.
#[test]
fn multiply_linked_git_index_is_not_selected_for_original_mount() {
    let root = tempfile::tempdir().unwrap();
    let repo = root.path().join("repo");
    fs::create_dir(&repo).unwrap();
    let initialized = Command::new("sh")
        .args(["-c", "umask 022; git init -q"])
        .current_dir(&repo)
        .status()
        .unwrap();
    assert!(initialized.success());
    git(&repo, &["config", "user.name", "Synthetic Test"]);
    git(&repo, &["config", "user.email", "test@example.invalid"]);
    fs::write(repo.join("tracked.txt"), "tracked\n").unwrap();
    git(&repo, &["add", "tracked.txt"]);
    git(&repo, &["commit", "-q", "-m", "fixture"]);
    set_public_git_modes(&repo.join(".git"));
    fs::hard_link(repo.join(".git/index"), root.path().join("index-alias")).unwrap();

    let workspace = crate::execution::docker::sandbox::ValidatedWorkspace::inspect(&repo).unwrap();
    assert!(!workspace.git_metadata_readable_to_rootless_user());
}

/// HEAD selection opens pinned metadata nonblocking and rejects a FIFO instead
/// of reading an unbounded path. Requires local Git and `mkfifo`, with low setup
/// cost and no Docker or build.
#[test]
fn fifo_git_head_is_rejected_without_blocking_selection() {
    let root = tempfile::tempdir().unwrap();
    let repo = root.path().join("repo");
    fs::create_dir(&repo).unwrap();
    let initialized = Command::new("sh")
        .args(["-c", "umask 022; git init -q"])
        .current_dir(&repo)
        .status()
        .unwrap();
    assert!(initialized.success());
    git(&repo, &["config", "user.name", "Synthetic Test"]);
    git(&repo, &["config", "user.email", "test@example.invalid"]);
    fs::write(repo.join("tracked.txt"), "tracked\n").unwrap();
    git(&repo, &["add", "tracked.txt"]);
    git(&repo, &["commit", "-q", "-m", "fixture"]);
    set_public_git_modes(&repo.join(".git"));
    fs::remove_file(repo.join(".git/HEAD")).unwrap();
    assert!(
        Command::new("mkfifo")
            .arg(repo.join(".git/HEAD"))
            .status()
            .unwrap()
            .success()
    );

    let workspace = crate::execution::docker::sandbox::ValidatedWorkspace::inspect(&repo).unwrap();
    assert!(!workspace.git_metadata_readable_to_rootless_user());
}

/// A nested packed branch without its former loose-ref parent still resolves
/// through pinned `packed-refs` metadata. Requires local Git and a temporary
/// filesystem; no Docker or build is needed.
#[test]
fn nested_packed_head_resolves_when_loose_ref_parent_is_absent() {
    let root = tempfile::tempdir().unwrap();
    let repo = root.path().join("repo");
    fs::create_dir(&repo).unwrap();
    let initialized = Command::new("sh")
        .args(["-c", "umask 022; git init -q"])
        .current_dir(&repo)
        .status()
        .unwrap();
    assert!(initialized.success());
    git(&repo, &["config", "user.name", "Synthetic Test"]);
    git(&repo, &["config", "user.email", "test@example.invalid"]);
    git(&repo, &["checkout", "-q", "-b", "feature/deep/branch"]);
    fs::write(repo.join("tracked.txt"), "tracked\n").unwrap();
    git(&repo, &["add", "tracked.txt"]);
    git(&repo, &["commit", "-q", "-m", "fixture"]);
    git(&repo, &["pack-refs", "--all", "--prune"]);
    let reference = "refs/heads/feature/deep/branch";
    assert!(!repo.join(".git").join(reference).exists());
    let packed = fs::read_to_string(repo.join(".git/packed-refs")).unwrap();
    assert!(packed.lines().any(|line| line.ends_with(reference)));
    match fs::remove_dir_all(repo.join(".git/refs/heads/feature")) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => panic!("remove empty loose-ref parent: {error}"),
    }
    set_public_git_modes(&repo.join(".git"));

    let workspace = crate::execution::docker::sandbox::ValidatedWorkspace::inspect(&repo).unwrap();
    assert!(workspace.git_metadata_readable_to_rootless_user());
    assert_eq!(
        git_output(&repo, &["rev-parse", "--verify", "HEAD"]).len(),
        40
    );
}
