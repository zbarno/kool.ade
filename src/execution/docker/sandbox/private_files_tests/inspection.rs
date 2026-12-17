use std::{fs, process::Command};

use super::{CargoGitSnapshot, git, git_output, git_output_with_git_dir};

/// Production boundary: an implementation container gets a sanitized,
/// read-only Git view with the assigned branch and reachable prior commits.
/// This exercises pinned object staging and Git against synthetic metadata;
/// local Git and a temporary filesystem are required, but no Docker/network.
#[cfg(target_os = "linux")]
#[test]
fn inspection_snapshot_exposes_assigned_history_without_source_config() {
    use std::os::unix::fs::PermissionsExt;

    let root = tempfile::tempdir().unwrap();
    let repo = root.path().join("repo");
    let staging = root.path().join("execution-staging");
    fs::create_dir(&repo).unwrap();
    fs::create_dir(&staging).unwrap();
    git(&repo, &["init", "-q"]);
    git(&repo, &["config", "user.name", "Synthetic Test"]);
    git(&repo, &["config", "user.email", "test@example.invalid"]);
    fs::write(repo.join("tracked.txt"), "first\n").unwrap();
    git(&repo, &["add", "tracked.txt"]);
    git(&repo, &["commit", "-q", "-m", "first"]);
    let prior = git_output(&repo, &["rev-parse", "HEAD"]);
    fs::write(repo.join("tracked.txt"), "second\n").unwrap();
    git(&repo, &["commit", "-qam", "second"]);
    let head = git_output(&repo, &["rev-parse", "HEAD"]);
    let branch = git_output(&repo, &["symbolic-ref", "--short", "HEAD"]);
    git(&repo, &["branch", "unrelated-ref", &prior]);
    fs::write(repo.join("staged.txt"), "staged blob\n").unwrap();
    git(&repo, &["add", "staged.txt"]);
    let unreachable_file = root.path().join("unreachable.txt");
    fs::write(&unreachable_file, "unreachable object\n").unwrap();
    let unreachable = git_output(
        &repo,
        &["hash-object", "-w", unreachable_file.to_str().unwrap()],
    );
    let fsmonitor_marker = root.path().join("fsmonitor-was-run");
    let mut source_config = fs::read_to_string(repo.join(".git/config")).unwrap();
    source_config.push_str(&format!(
        "\n[core]\n\tfsmonitor = !touch {}\n",
        fsmonitor_marker.display()
    ));
    fs::write(repo.join(".git/config"), source_config).unwrap();
    fs::write(repo.join("untracked.txt"), "untracked\n").unwrap();
    fs::set_permissions(repo.join(".git"), fs::Permissions::from_mode(0o700)).unwrap();
    fs::set_permissions(repo.join(".git/index"), fs::Permissions::from_mode(0o600)).unwrap();

    let workspace = crate::execution::docker::sandbox::ValidatedWorkspace::inspect(&repo).unwrap();
    let execution_id = uuid::Uuid::new_v4().hyphenated().to_string();
    let snapshot = CargoGitSnapshot::plan_inspection(&staging, &execution_id).unwrap();
    snapshot.populate(&staging, &workspace).unwrap();
    let mut body = bollard::models::ContainerCreateBody {
        env: Some(vec![
            "GIT_CONFIG_COUNT=1".into(),
            "GIT_CONFIG_KEY_0=safe.directory".into(),
            "GIT_CONFIG_VALUE_0=/workspace".into(),
        ]),
        host_config: Some(bollard::models::HostConfig {
            mounts: Some(vec![
                super::super::bind_mount(&repo.join(".git"), "/workspace/.git", true, false)
                    .unwrap(),
                super::super::bind_mount(&repo, "/workspace/cache", true, false).unwrap(),
            ]),
            ..Default::default()
        }),
        ..Default::default()
    };
    super::super::replace_git_metadata_mount(&mut body, &snapshot.git_path()).unwrap();
    let environment = body.env.as_deref().unwrap();
    assert!(environment.contains(&"GIT_CONFIG_COUNT=1".to_owned()));
    assert!(environment.contains(&"GIT_CONFIG_KEY_0=safe.directory".to_owned()));
    assert!(environment.contains(&"GIT_CONFIG_VALUE_0=/workspace".to_owned()));
    let mounts = body.host_config.unwrap().mounts.unwrap();
    assert_eq!(mounts.len(), 2);
    let mount = mounts
        .iter()
        .find(|mount| mount.target.as_deref() == Some("/workspace/.git"))
        .unwrap();
    assert_eq!(
        mount.source.as_deref(),
        Some(snapshot.git_path().to_str().unwrap())
    );
    assert_eq!(mount.read_only, Some(true));
    assert!(
        mounts
            .iter()
            .any(|mount| mount.target.as_deref() == Some("/workspace/cache"))
    );

    let git_dir = snapshot.git_path();
    assert_eq!(
        git_output_with_git_dir(&repo, &git_dir, &["status", "--short"]),
        "A  staged.txt\n?? untracked.txt"
    );
    assert!(git_output_with_git_dir(&repo, &git_dir, &["log", "--oneline"]).contains("second"));
    assert_eq!(
        git_output_with_git_dir(&repo, &git_dir, &["diff", "--cached", "--name-only"]),
        "staged.txt"
    );
    assert_eq!(
        git_output_with_git_dir(&repo, &git_dir, &["rev-parse", "HEAD"]),
        head
    );
    assert_eq!(
        git_output_with_git_dir(&repo, &git_dir, &["branch", "--show-current"]),
        branch
    );
    assert!(git_output_with_git_dir(&repo, &git_dir, &["show", &prior]).contains("first"));
    let staged_config = fs::read_to_string(git_dir.join("config")).unwrap();
    assert!(!staged_config.contains("fsmonitor"));
    assert!(!fsmonitor_marker.exists());
    assert!(
        !git_output_with_git_dir(&repo, &git_dir, &["branch", "--list"]).contains("unrelated-ref")
    );
    let absent_object = Command::new("git")
        .arg(format!("--git-dir={}", git_dir.display()))
        .args(["cat-file", "-e", &unreachable])
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .status()
        .unwrap();
    assert!(!absent_object.success());
    assert_eq!(git_output(&repo, &["rev-parse", "HEAD"]), head);
    assert!(git_dir.join("objects/pack").read_dir().unwrap().count() >= 1);
    CargoGitSnapshot::cleanup(&staging, &execution_id).unwrap();
    assert!(!staging.join("cargo-git-index").join(execution_id).exists());
}

/// Malformed source metadata fails closed and removes its execution staging.
#[cfg(target_os = "linux")]
#[test]
fn inspection_rejects_symlinked_loose_objects_and_cleans_staging() {
    use std::os::unix::fs::symlink;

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
    let head = git_output(&repo, &["rev-parse", "HEAD"]);
    let loose = repo.join(".git/objects").join(&head[..2]).join(&head[2..]);
    let saved = root.path().join("saved-object");
    let outside = root.path().join("outside-object");
    fs::rename(&loose, &saved).unwrap();
    fs::copy(&saved, &outside).unwrap();
    symlink(&outside, &loose).unwrap();

    let workspace = crate::execution::docker::sandbox::ValidatedWorkspace::inspect(&repo).unwrap();
    let execution_id = uuid::Uuid::new_v4().hyphenated().to_string();
    let snapshot = CargoGitSnapshot::plan_inspection(&staging, &execution_id).unwrap();
    assert!(snapshot.populate(&staging, &workspace).is_err());
    assert!(!snapshot.git_path().exists());

    fs::remove_file(&loose).unwrap();
    fs::rename(&saved, &loose).unwrap();
    fs::write(
        repo.join(".git/objects/info/alternates"),
        root.path().join("outside-objects").display().to_string(),
    )
    .unwrap();
    let workspace = crate::execution::docker::sandbox::ValidatedWorkspace::inspect(&repo).unwrap();
    let second_id = uuid::Uuid::new_v4().hyphenated().to_string();
    let second = CargoGitSnapshot::plan_inspection(&staging, &second_id).unwrap();
    assert!(second.populate(&staging, &workspace).is_err());
    assert!(!second.git_path().exists());
}
