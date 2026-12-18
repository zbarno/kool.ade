use std::fs;

use super::{CargoGitSnapshot, git};

/// Production boundary: the app-owned Cargo snapshot copy must have stable
/// identity when Git rewrites only index stat data, while staged content still
/// invalidates it. Git's real index and raw final validation remain untouched.
/// This requires local Git and a temporary filesystem, with no Docker/network.
#[cfg(unix)]
#[test]
fn cargo_snapshot_reuses_stat_only_index_rewrites() {
    let root = tempfile::tempdir().unwrap();
    let repo = root.path().join("repo");
    let staging = root.path().join("staging");
    fs::create_dir(&repo).unwrap();
    fs::create_dir(&staging).unwrap();
    let repo = repo.canonicalize().unwrap();
    let staging = staging.canonicalize().unwrap();
    git(&repo, &["init", "-q", "--object-format=sha1"]);
    git(&repo, &["config", "user.name", "Synthetic Test"]);
    git(&repo, &["config", "user.email", "test@example.invalid"]);
    git(&repo, &["config", "index.version", "2"]);
    fs::write(repo.join("tracked.txt"), "tracked\n").unwrap();
    git(&repo, &["add", "tracked.txt"]);
    git(&repo, &["commit", "-q", "-m", "fixture"]);

    let original_raw = fs::read(repo.join(".git/index")).unwrap();
    let first_workspace =
        crate::execution::docker::sandbox::ValidatedWorkspace::inspect(&repo).unwrap();
    let first_id = uuid::Uuid::new_v4().hyphenated().to_string();
    let first = CargoGitSnapshot::plan(&staging, &first_id).unwrap();
    let first_identity = first.populate(&staging, &first_workspace).unwrap();
    let first_copy = fs::read(first.git_path().join("index")).unwrap();
    assert_ne!(original_raw, first_copy);
    CargoGitSnapshot::cleanup(&staging, &first_id).unwrap();

    git(&repo, &["read-tree", "--empty"]);
    git(&repo, &["read-tree", "HEAD"]);
    let rewritten_raw = fs::read(repo.join(".git/index")).unwrap();
    assert_ne!(
        original_raw, rewritten_raw,
        "fixture must exercise an index rewrite"
    );
    let second_workspace =
        crate::execution::docker::sandbox::ValidatedWorkspace::inspect(&repo).unwrap();
    let second_id = uuid::Uuid::new_v4().hyphenated().to_string();
    let second = CargoGitSnapshot::plan(&staging, &second_id).unwrap();
    let second_identity = second.populate(&staging, &second_workspace).unwrap();
    let second_copy = fs::read(second.git_path().join("index")).unwrap();
    assert_eq!(first_identity, second_identity);
    assert_eq!(first_copy, second_copy);
    assert_eq!(rewritten_raw, second_copy);
    assert_eq!(fs::read(repo.join(".git/index")).unwrap(), rewritten_raw);
    CargoGitSnapshot::cleanup(&staging, &second_id).unwrap();

    fs::write(repo.join("staged.txt"), "new staged content\n").unwrap();
    git(&repo, &["add", "staged.txt"]);
    let staged_workspace =
        crate::execution::docker::sandbox::ValidatedWorkspace::inspect(&repo).unwrap();
    let staged_id = uuid::Uuid::new_v4().hyphenated().to_string();
    let staged = CargoGitSnapshot::plan(&staging, &staged_id).unwrap();
    let staged_identity = staged.populate(&staging, &staged_workspace).unwrap();
    assert_ne!(second_identity, staged_identity);
    CargoGitSnapshot::cleanup(&staging, &staged_id).unwrap();
}
