use super::*;
use crate::artifacts::planning_store::StoreMode;
use std::path::{Path, PathBuf};

#[cfg(unix)]
#[test]
fn timed_transaction_lock_rejects_symlink_without_touching_target() {
    use sha2::{Digest, Sha256};

    let root = tempfile::tempdir().unwrap();
    let target = root.path().join("target");
    std::fs::write(&target, b"untouched").unwrap();
    let identity = "synthetic-lock-identity";
    let lock_path = root.path().join(format!(
        "{LOCK}-{:x}.lock",
        Sha256::digest(identity.as_bytes())
    ));
    std::os::unix::fs::symlink(&target, &lock_path).unwrap();

    assert!(
        acquire_lock_timeout(root.path(), identity, std::time::Duration::from_millis(10)).is_err()
    );
    assert_eq!(std::fs::read(target).unwrap(), b"untouched");
}

struct TempDir {
    root: PathBuf,
    _environment: crate::test_support::ProcessEnvironmentGuard,
}

impl TempDir {
    fn new() -> Self {
        let mut environment = crate::test_support::ProcessEnvironmentGuard::new();
        let root = std::env::temp_dir().join(format!("koolade-store-tx-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        environment.set("KOOLADE_HOME", root.join("koolade-home"));
        Self {
            root,
            _environment: environment,
        }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[test]
fn interrupted_transaction_recovers_after_restart_then_retries() {
    let temp = TempDir::new();
    let root = temp.root.join("planning");
    std::fs::create_dir_all(&root).unwrap();
    let store = PlanningStore::new(uuid::Uuid::new_v4(), &root, StoreMode::ManagedLocal);
    store.atomic_write("planning/a.md", b"before a").unwrap();
    store.atomic_write("planning/b.md", b"before b").unwrap();
    let changes = vec![
        ("planning/a.md".into(), b"after a".to_vec()),
        ("planning/b.md".into(), b"after b".to_vec()),
    ];

    assert!(apply_store_with_interruption(&store, &changes, None, Some(1)).is_err());
    assert_eq!(store.read("planning/a.md").unwrap(), b"after a");
    assert_eq!(store.read("planning/b.md").unwrap(), b"before b");

    let restarted = PlanningStore::new(store.project_id, &root, StoreMode::ManagedLocal);
    assert!(restarted.recover().unwrap());
    assert_eq!(restarted.read("planning/a.md").unwrap(), b"before a");
    assert_eq!(restarted.read("planning/b.md").unwrap(), b"before b");
    assert_eq!(restarted.transaction(&changes, None).unwrap().len(), 2);
    assert_eq!(restarted.read("planning/a.md").unwrap(), b"after a");
    assert_eq!(restarted.read("planning/b.md").unwrap(), b"after b");
}

/// Production boundary: the project-state gate and PlanningStore transaction
/// journal use separate kernel-backed locks and private roots. A path/size test
/// cannot prove both owners can coexist without blocking or aliasing. Local
/// temporary files only; no services; low setup cost.
#[test]
fn project_state_and_transaction_locks_keep_distinct_live_namespaces() {
    let temp = TempDir::new();
    let code = temp.root.join("code");
    let planning = temp.root.join("planning");
    std::fs::create_dir_all(&code).unwrap();
    std::fs::create_dir_all(&planning).unwrap();
    let store = PlanningStore::new(uuid::Uuid::new_v4(), &planning, StoreMode::ManagedLocal);
    let project_gate = crate::artifacts::locks::acquire_project_state_gate(&code).unwrap();
    let transaction_root = transaction_root(&store).unwrap();
    let transaction_guard = acquire_lock(&transaction_root, &store_identity(&store)).unwrap();
    let project_lock_root = crate::persistence::state_root().join("locks");
    let project_lock = std::fs::read_dir(&project_lock_root)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| {
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("project-state-")
        })
        .expect("the live project-state lock is recorded in its own namespace");
    let transaction_lock = std::fs::read_dir(&transaction_root)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| {
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("koolade-planning-store-lock-")
        })
        .expect("the live transaction lock is recorded in its own namespace");
    assert_ne!(project_lock, transaction_lock);
    assert_ne!(project_lock.parent(), transaction_lock.parent());
    assert!(project_lock.exists());
    assert!(transaction_lock.exists());
    drop(transaction_guard);
    drop(project_gate);
}

#[test]
fn interrupted_transaction_recovers_across_git_availability_changes() {
    let temp = TempDir::new();
    let root = temp.root.join("planning");
    std::fs::create_dir_all(&root).unwrap();
    let code = temp.root.join("code");
    std::fs::create_dir_all(&code).unwrap();
    let store = PlanningStore::new(uuid::Uuid::new_v4(), &root, StoreMode::ManagedLocal);
    store.atomic_write("planning/a.md", b"before a").unwrap();
    store.atomic_write("planning/b.md", b"before b").unwrap();
    let changes = vec![
        ("planning/a.md".into(), b"after a".to_vec()),
        ("planning/b.md".into(), b"after b".to_vec()),
    ];
    let journal_root = transaction_root(&store).unwrap();

    assert!(apply_store_with_interruption(&store, &changes, None, Some(1)).is_err());
    assert!(
        std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(&code)
            .status()
            .unwrap()
            .success()
    );
    assert_eq!(transaction_root(&store).unwrap(), journal_root);
    let restarted = PlanningStore::new(store.project_id, &root, StoreMode::ManagedLocal);
    assert!(restarted.recover().unwrap());
    assert_eq!(restarted.read("planning/a.md").unwrap(), b"before a");
    assert_eq!(restarted.read("planning/b.md").unwrap(), b"before b");

    assert!(apply_store_with_interruption(&restarted, &changes, None, Some(1)).is_err());
    let hidden_git_metadata = code.with_extension("git-offline");
    std::fs::rename(code.join(".git"), &hidden_git_metadata).unwrap();
    assert!(restarted.recover().unwrap());
    assert_eq!(restarted.read("planning/a.md").unwrap(), b"before a");
    assert_eq!(restarted.read("planning/b.md").unwrap(), b"before b");
    assert_eq!(restarted.transaction(&changes, None).unwrap().len(), 2);
    assert_eq!(restarted.read("planning/a.md").unwrap(), b"after a");
    assert!(!std::fs::read_dir(&root).unwrap().any(|entry| {
        entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .contains("transaction")
    }));
    let _ = std::fs::remove_dir_all(hidden_git_metadata);
}

#[test]
fn transaction_removals_are_atomic_and_recoverable() {
    let temp = TempDir::new();
    let root = temp.root.join("planning");
    std::fs::create_dir_all(&root).unwrap();
    let store = PlanningStore::new(uuid::Uuid::new_v4(), &root, StoreMode::ManagedLocal);
    store.atomic_write("planning/a.md", b"old").unwrap();
    store.atomic_write("planning/b.md", b"old b").unwrap();
    store
        .atomic_write("planning/remove.md", b"remove me")
        .unwrap();
    store
        .atomic_write("planning/remove-too.md", b"also remove me")
        .unwrap();
    let expected = store.revision().unwrap();
    let changes = vec![
        ("planning/a.md".into(), b"new".to_vec()),
        ("planning/b.md".into(), b"new b".to_vec()),
    ];
    let removals = vec![
        "planning/remove.md".to_owned(),
        "planning/remove-too.md".to_owned(),
    ];

    assert!(apply_store_inner(&store, &changes, &removals, Some(&expected), Some(3)).is_err());
    assert_eq!(store.read("planning/a.md").unwrap(), b"new");
    assert_eq!(store.read("planning/b.md").unwrap(), b"new b");
    assert!(matches!(
        store.read("planning/remove.md"),
        Err(StoreError::Io { source, .. }) if source.kind() == std::io::ErrorKind::NotFound
    ));
    assert_eq!(
        store.read("planning/remove-too.md").unwrap(),
        b"also remove me"
    );
    assert!(store.recover().unwrap());
    assert_eq!(store.read("planning/a.md").unwrap(), b"old");
    assert_eq!(store.read("planning/b.md").unwrap(), b"old b");
    assert_eq!(store.read("planning/remove.md").unwrap(), b"remove me");
    assert_eq!(
        store.read("planning/remove-too.md").unwrap(),
        b"also remove me"
    );

    let (paths, revision) = store
        .transaction_with_removals_and_revision(&changes, &removals, Some(&expected))
        .unwrap();
    assert_eq!(paths.len(), 4);
    assert_eq!(revision, store.revision().unwrap());
    assert_eq!(store.read("planning/a.md").unwrap(), b"new");
    assert!(matches!(
        store.read("planning/remove.md"),
        Err(StoreError::Io { source, .. }) if source.kind() == std::io::ErrorKind::NotFound
    ));
}

#[test]
fn local_repository_knowledge_cache_does_not_advance_planning_revision() {
    let temp = TempDir::new();
    let root = temp.root.join("planning");
    std::fs::create_dir_all(&root).unwrap();
    let store = PlanningStore::new(uuid::Uuid::new_v4(), &root, StoreMode::ManagedLocal);
    store
        .atomic_write("planning/spec.md", b"published state")
        .unwrap();
    let revision = store.revision().unwrap();

    store
        .atomic_write("knowledge/repository-profiles.json", b"derived cache")
        .unwrap();

    assert_eq!(store.revision().unwrap(), revision);
}

#[test]
fn linked_worktrees_keep_recovery_journals_scoped_to_each_store_root() {
    let temp = TempDir::new();
    let code = temp.root.join("code");
    let first = code.join("first");
    let second = code.join("second");
    std::fs::create_dir_all(&first).unwrap();
    let git = |dir: &Path, args: &[&str]| {
        let output = std::process::Command::new("git")
            .args(args)
            .current_dir(dir)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    git(&first, &["init", "-q", "-b", "main"]);
    git(&first, &["config", "user.name", "Koolade Test"]);
    git(&first, &["config", "user.email", "koolade@example.test"]);
    std::fs::write(first.join("tracked.txt"), "base").unwrap();
    git(&first, &["add", "tracked.txt"]);
    git(&first, &["commit", "-qm", "base"]);
    git(
        &first,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "second",
            second.to_str().unwrap(),
        ],
    );
    let store_a = PlanningStore::new(
        uuid::Uuid::new_v4(),
        temp.root.join("private-state/first"),
        StoreMode::ManagedLocal,
    );
    let store_b = PlanningStore::new(
        uuid::Uuid::new_v4(),
        temp.root.join("private-state/second"),
        StoreMode::ManagedLocal,
    );
    assert_eq!(
        transaction_root(&store_a).unwrap(),
        transaction_root(&store_b).unwrap()
    );
    store_a
        .atomic_write("planning/a.md", b"worktree a old")
        .unwrap();
    store_a
        .atomic_write("planning/b.md", b"worktree a second")
        .unwrap();
    store_b
        .atomic_write("planning/a.md", b"worktree b own data")
        .unwrap();
    let changes = vec![
        ("planning/a.md".into(), b"worktree a new".to_vec()),
        ("planning/b.md".into(), b"worktree a updated".to_vec()),
    ];

    assert!(apply_store_with_interruption(&store_a, &changes, None, Some(1)).is_err());
    assert!(!store_b.recover().unwrap());
    assert_eq!(
        store_b.read("planning/a.md").unwrap(),
        b"worktree b own data"
    );
    assert!(store_a.recover().unwrap());
    assert_eq!(store_a.read("planning/a.md").unwrap(), b"worktree a old");
    assert_eq!(store_a.read("planning/b.md").unwrap(), b"worktree a second");
}
