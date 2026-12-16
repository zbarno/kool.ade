use std::fs;

use super::{CargoGitSnapshot, git};

/// Production boundary: repeated app-owned snapshot population must preserve
/// Cargo's watched Git metadata timestamps while identity follows staged bytes.
/// A hash-only unit test cannot prove staged filesystem mtimes and bytes agree.
/// Local Git and a temporary filesystem are required; Docker/network are not.
#[cfg(unix)]
#[test]
fn identity_is_stable_and_tracks_staged_index_bytes() {
    use std::os::unix::fs::PermissionsExt;

    let root = tempfile::tempdir().unwrap();
    let repo = root.path().join("repo");
    let staging = root.path().join("staging");
    fs::create_dir(&repo).unwrap();
    fs::create_dir(&staging).unwrap();
    let repo = repo.canonicalize().unwrap();
    let staging = staging.canonicalize().unwrap();
    git(&repo, &["init", "-q"]);
    git(&repo, &["config", "user.name", "Synthetic Test"]);
    git(&repo, &["config", "user.email", "test@example.invalid"]);
    fs::write(repo.join("tracked.txt"), "tracked\n").unwrap();
    git(&repo, &["add", "tracked.txt"]);
    git(&repo, &["commit", "-q", "-m", "fixture"]);
    let workspace = crate::execution::docker::sandbox::ValidatedWorkspace::inspect(&repo).unwrap();

    let first_id = uuid::Uuid::new_v4().hyphenated().to_string();
    let first = CargoGitSnapshot::plan(&staging, &first_id).unwrap();
    let first_identity = first.populate(&staging, &workspace).unwrap();
    let staged_git_dir = first.git_path();
    assert_eq!(fs::read(staged_git_dir.join("packed-refs")).unwrap(), b"");
    for name in ["HEAD", "index", "packed-refs"] {
        assert_eq!(
            fs::metadata(staged_git_dir.join(name))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o444
        );
    }
    let paths = ["HEAD", "index", "packed-refs"].map(|name| {
        fs::metadata(staged_git_dir.join(name))
            .unwrap()
            .modified()
            .unwrap()
    });
    let watched_dirs = [
        staged_git_dir.clone(),
        staged_git_dir.join("refs"),
        staged_git_dir.join("refs/heads"),
    ]
    .map(|path| fs::metadata(path).unwrap().modified().unwrap());
    CargoGitSnapshot::cleanup(&staging, &first_id).unwrap();

    let second_id = uuid::Uuid::new_v4().hyphenated().to_string();
    let second = CargoGitSnapshot::plan(&staging, &second_id).unwrap();
    let second_identity = second.populate(&staging, &workspace).unwrap();
    assert_eq!(first_identity, second_identity);
    let second_git = second.git_path();
    for (name, expected) in ["HEAD", "index", "packed-refs"].into_iter().zip(paths) {
        assert_eq!(
            fs::metadata(second_git.join(name))
                .unwrap()
                .modified()
                .unwrap(),
            expected
        );
    }
    for (path, expected) in [
        second_git.clone(),
        second_git.join("refs"),
        second_git.join("refs/heads"),
    ]
    .into_iter()
    .zip(watched_dirs)
    {
        assert_eq!(fs::metadata(path).unwrap().modified().unwrap(), expected);
    }
    CargoGitSnapshot::cleanup(&staging, &second_id).unwrap();

    fs::write(repo.join("new.txt"), "new staged input\n").unwrap();
    git(&repo, &["add", "new.txt"]);
    let changed_workspace =
        crate::execution::docker::sandbox::ValidatedWorkspace::inspect(&repo).unwrap();
    let third_id = uuid::Uuid::new_v4().hyphenated().to_string();
    let third = CargoGitSnapshot::plan(&staging, &third_id).unwrap();
    let changed_identity = third.populate(&staging, &changed_workspace).unwrap();
    assert_ne!(first_identity, changed_identity);
    CargoGitSnapshot::cleanup(&staging, &third_id).unwrap();

    let index = fs::read(repo.join(".git/index")).unwrap();
    git(&repo, &["commit", "-q", "-m", "second fixture commit"]);
    fs::write(repo.join(".git/index"), index).unwrap();
    let changed_head_workspace =
        crate::execution::docker::sandbox::ValidatedWorkspace::inspect(&repo).unwrap();
    let fourth_id = uuid::Uuid::new_v4().hyphenated().to_string();
    let fourth = CargoGitSnapshot::plan(&staging, &fourth_id).unwrap();
    let changed_head_identity = fourth.populate(&staging, &changed_head_workspace).unwrap();
    assert_ne!(changed_identity, changed_head_identity);
    CargoGitSnapshot::cleanup(&staging, &fourth_id).unwrap();
}
