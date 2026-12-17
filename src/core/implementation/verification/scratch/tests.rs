use super::*;
use std::{
    cell::Cell,
    process::Command,
    sync::{Arc, atomic::AtomicBool, mpsc},
    time::{Duration, Instant, UNIX_EPOCH},
};

fn runner() -> Runner {
    let (progress, _updates) = mpsc::channel();
    Runner {
        gh: "gh".into(),
        runtime_config_source: None,
        deadline: Instant::now() + Duration::from_secs(30),
        cancel: Arc::new(AtomicBool::new(false)),
        progress,
        authorization_verifier: None,
    }
}

fn git(repo: &Path, args: &[&str]) -> String {
    let mut command = Command::new("git");
    for name in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_COMMON_DIR",
        "GIT_OBJECT_DIRECTORY",
        "GIT_OBJECT_DIRECTORY_RELATIVE",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES_RELATIVE",
        "GIT_NAMESPACE",
        "GIT_PREFIX",
        "GIT_CEILING_DIRECTORIES",
        "GIT_DISCOVERY_ACROSS_FILESYSTEM",
        "GIT_CONFIG",
        "GIT_CONFIG_SYSTEM",
        "GIT_CONFIG_GLOBAL",
        "GIT_CONFIG_NOSYSTEM",
        "GIT_CONFIG_COUNT",
        "GIT_CONFIG_PARAMETERS",
    ] {
        command.env_remove(name);
    }
    let output = command.args(args).current_dir(repo).output().unwrap();
    assert!(
        output.status.success(),
        "git {} failed: {}",
        args.join(" "),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

/// Production boundary: exercises report clone creation and the real
/// `workspace_revision` Git status/diff fingerprint. Both clone indexes must
/// remain byte-identical after fingerprinting, and their fingerprints must
/// remain stable despite distinct checkout metadata. A helper-only unit test
/// cannot prove Git index serialization behavior. Requires local Git and a
/// small fixture; no Docker or network.
#[test]
fn report_clones_have_deterministic_head_indexes_and_preserve_source_inputs() {
    let fixture = tempfile::tempdir().unwrap();
    let source = fixture.path().join("task");
    std::fs::create_dir_all(&source).unwrap();
    git(&source, &["init", "-q", "-b", "fix/test"]);
    git(&source, &["config", "user.name", "Verification Fixture"]);
    git(
        &source,
        &[
            "config",
            "user.email",
            "verification-fixture@users.noreply.github.com",
        ],
    );
    std::fs::write(source.join(".gitattributes"), "* text eol=lf\n").unwrap();
    std::fs::write(source.join("tracked.txt"), "committed input\n").unwrap();
    git(&source, &["add", ".gitattributes", "tracked.txt"]);
    git(&source, &["commit", "-q", "-m", "fixture"]);
    std::fs::write(source.join("tracked.txt"), "unstaged edit\n").unwrap();
    std::fs::write(source.join("untracked.txt"), "untracked input\n").unwrap();

    let source_index = std::fs::read(source.join(".git/index")).unwrap();
    let head = git(&source, &["rev-parse", "HEAD"]);
    let state: Implementation = serde_json::from_value(serde_json::json!({
        "ticket": "task.md",
        "ticket_text": "Synthetic verification task",
        "branch": "fix/test",
        "base": "main",
        "base_commit": head,
        "task_repository": source,
        "task_repository_allocation_key": "test-task-0123456789abcdef",
        "task_repository_kind": "clone",
        "status": "implementing",
        "detail": "",
        "pr_url": null,
        "verified_head": null
    }))
    .unwrap();
    let artifact_dir = fixture.path().join("artifacts");
    std::fs::create_dir_all(&artifact_dir).unwrap();
    let runner = runner();

    let first = ReportCheckClone::create(&state, &artifact_dir, &runner).unwrap();
    let first_checkout_path = first.path().join("tracked.txt");
    std::fs::File::open(&first_checkout_path)
        .unwrap()
        .set_times(std::fs::FileTimes::new().set_modified(UNIX_EPOCH + Duration::from_secs(1)))
        .unwrap();
    let second = ReportCheckClone::create(&state, &artifact_dir, &runner).unwrap();
    let first_checkout = std::fs::metadata(first_checkout_path).unwrap();
    let second_checkout = std::fs::metadata(second.path().join("tracked.txt")).unwrap();
    let first_index_before = std::fs::read(first.path().join(".git/index")).unwrap();
    let second_index_before = std::fs::read(second.path().join(".git/index")).unwrap();
    let first_revision = crate::core::implementation::verification::checkpoint::workspace_revision(
        &runner,
        &artifact_dir,
        first.path(),
    )
    .unwrap();
    let second_revision =
        crate::core::implementation::verification::checkpoint::workspace_revision(
            &runner,
            &artifact_dir,
            second.path(),
        )
        .unwrap();
    let first_index_after = std::fs::read(first.path().join(".git/index")).unwrap();
    let second_index_after = std::fs::read(second.path().join(".git/index")).unwrap();
    let first_revision_after =
        crate::core::implementation::verification::checkpoint::workspace_revision(
            &runner,
            &artifact_dir,
            first.path(),
        )
        .unwrap();
    let second_revision_after =
        crate::core::implementation::verification::checkpoint::workspace_revision(
            &runner,
            &artifact_dir,
            second.path(),
        )
        .unwrap();

    assert_eq!(git(first.path(), &["rev-parse", "HEAD"]), head);
    assert_eq!(git(second.path(), &["rev-parse", "HEAD"]), head);
    assert_eq!(first_revision, second_revision);
    assert_eq!(first_revision, first_revision_after);
    assert_eq!(second_revision, second_revision_after);
    assert_eq!(first_index_before, first_index_after);
    assert_eq!(second_index_before, second_index_after);
    assert_eq!(
        std::fs::read(first.path().join(".git/index")).unwrap(),
        std::fs::read(second.path().join(".git/index")).unwrap()
    );
    assert_eq!(
        std::fs::read_to_string(first.path().join("tracked.txt")).unwrap(),
        "unstaged edit\n"
    );
    assert_eq!(
        std::fs::read_to_string(second.path().join("tracked.txt")).unwrap(),
        "unstaged edit\n"
    );
    assert_eq!(
        std::fs::read_to_string(first.path().join("untracked.txt")).unwrap(),
        "untracked input\n"
    );
    assert_eq!(
        std::fs::read_to_string(second.path().join("untracked.txt")).unwrap(),
        "untracked input\n"
    );
    assert_ne!(
        first_checkout.modified().unwrap(),
        second_checkout.modified().unwrap()
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        assert_ne!(first_checkout.ino(), second_checkout.ino());
    }
    assert_eq!(
        std::fs::read(source.join(".git/index")).unwrap(),
        source_index
    );
}

#[test]
fn report_clone_environment_validator_runs_before_repository_or_artifact_operations() {
    let fixture = tempfile::tempdir().unwrap();
    let artifact_dir = fixture.path().join("must-not-be-created");
    let state: Implementation = serde_json::from_value(serde_json::json!({
        "ticket": "task.md",
        "ticket_text": "Synthetic verification task",
        "branch": "fix/test",
        "base": "main",
        "base_commit": "0123456789012345678901234567890123456789",
        "task_repository": fixture.path().join("missing-repository"),
        "task_repository_allocation_key": "test-task-0123456789abcdef",
        "task_repository_kind": "clone",
        "status": "implementing",
        "detail": "",
        "pr_url": null,
        "verified_head": null
    }))
    .unwrap();
    let called = Cell::new(false);
    let result = ReportCheckClone::create_with_git_environment_check(
        &state,
        &artifact_dir,
        &runner(),
        |name| {
            called.set(true);
            name == "GIT_INDEX_FILE"
        },
    );

    assert!(called.get());
    let error = result.err().expect("injected routing variable is rejected");
    assert!(error.to_string().contains("GIT_INDEX_FILE"));
    assert!(!artifact_dir.exists());
}

#[test]
fn scratch_directory_collision_preserves_the_preexisting_directory() {
    let fixture = tempfile::tempdir().unwrap();
    let path = fixture.path().join("verification-clone");
    std::fs::create_dir(&path).unwrap();
    std::fs::write(path.join("sentinel"), "preexisting").unwrap();

    assert!(create_scratch_directory(&path).is_err());
    assert_eq!(
        std::fs::read_to_string(path.join("sentinel")).unwrap(),
        "preexisting"
    );
}
