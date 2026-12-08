use super::*;
use std::{fs, process::Command};

#[test]
fn configured_origin_without_symbolic_default_never_pins_the_checked_out_branch() {
    let repository = tempfile::tempdir().unwrap();
    git(repository.path(), &["init", "--quiet", "-b", "main"]);
    git(repository.path(), &["config", "user.name", "Koolade Test"]);
    git(
        repository.path(),
        &["config", "user.email", "koolade-test@example.invalid"],
    );
    fs::write(repository.path().join("base.txt"), "base\n").unwrap();
    git(repository.path(), &["add", "."]);
    git(repository.path(), &["commit", "--quiet", "-m", "base"]);
    git(
        repository.path(),
        &["checkout", "--quiet", "-b", "feature/unpublished"],
    );
    git(
        repository.path(),
        &[
            "remote",
            "add",
            "origin",
            "https://example.invalid/koolade.git",
        ],
    );

    let error = discover_ref(repository.path()).unwrap_err();
    assert!(error.to_string().contains("checked-out branch is not used"));
}

#[test]
fn local_only_repository_prefers_a_conventional_branch_over_checkout() {
    let repository = tempfile::tempdir().unwrap();
    git(repository.path(), &["init", "--quiet", "-b", "main"]);
    git(repository.path(), &["config", "user.name", "Koolade Test"]);
    git(
        repository.path(),
        &["config", "user.email", "koolade-test@example.invalid"],
    );
    fs::write(repository.path().join("base.txt"), "base\n").unwrap();
    git(repository.path(), &["add", "."]);
    git(repository.path(), &["commit", "--quiet", "-m", "base"]);
    git(
        repository.path(),
        &["checkout", "--quiet", "-b", "feature/unpublished"],
    );

    assert_eq!(discover_ref(repository.path()).unwrap(), "refs/heads/main");
}

#[test]
fn local_task_repository_uses_a_commit_bound_application_cache_ref() {
    let repository = tempfile::tempdir().unwrap();
    git(
        repository.path(),
        &["init", "--quiet", "-b", "koolade/task"],
    );
    git(repository.path(), &["config", "user.name", "Koolade Test"]);
    git(
        repository.path(),
        &["config", "user.email", "koolade-test@example.invalid"],
    );
    fs::write(repository.path().join("base.txt"), "assigned baseline\n").unwrap();
    git(repository.path(), &["add", "."]);
    git(
        repository.path(),
        &["commit", "--quiet", "-m", "assigned baseline"],
    );
    let commit = git_output(repository.path(), &["rev-parse", "HEAD"]);
    let cache_ref = format!("refs/heads/koolade-cache/{commit}");
    git(repository.path(), &["update-ref", &cache_ref, &commit]);

    assert_eq!(discover_ref(repository.path()).unwrap(), cache_ref);
}

#[test]
fn local_task_repository_ignores_cache_refs_that_do_not_match_their_commit() {
    let repository = tempfile::tempdir().unwrap();
    git(
        repository.path(),
        &["init", "--quiet", "-b", "koolade/task"],
    );
    git(repository.path(), &["config", "user.name", "Koolade Test"]);
    git(
        repository.path(),
        &["config", "user.email", "koolade-test@example.invalid"],
    );
    fs::write(repository.path().join("base.txt"), "baseline\n").unwrap();
    git(repository.path(), &["add", "."]);
    git(repository.path(), &["commit", "--quiet", "-m", "baseline"]);
    let commit = git_output(repository.path(), &["rev-parse", "HEAD"]);
    git(
        repository.path(),
        &[
            "update-ref",
            &format!("refs/heads/koolade-cache/{}", "a".repeat(commit.len())),
            &commit,
        ],
    );

    let error = discover_ref(repository.path()).unwrap_err();
    assert!(error.to_string().contains("local-only repository"));
}

fn git(root: &Path, arguments: &[&str]) {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(arguments)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {arguments:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn git_output(root: &Path, arguments: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(arguments)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {arguments:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}
