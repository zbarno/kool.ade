use super::*;

#[test]
fn only_exact_pinned_sandbox_rust_gates_are_cacheable() {
    for command in [
        "cargo +1.98.1 fmt --all --check",
        "cargo +1.98.1 nextest run --locked --all-targets --no-fail-fast",
        "cargo +1.98.1 test --locked --doc",
        "cargo +1.98.1 clippy --locked --all-targets -- -D warnings",
        "cargo +1.98.1 nextest run --locked --offline --all-targets --no-fail-fast",
        "cargo +1.98.1 test --locked --offline --doc",
        "cargo +1.98.1 clippy --locked --offline --all-targets -- -D warnings",
        "cargo +1.98.1 clippy --locked --all-targets --offline -- -D warnings",
        "cargo +1.98.1 check --locked --offline --tests",
    ] {
        assert!(
            cacheable_command(command, true),
            "rejected exact Rust gate: {command}"
        );
    }
    assert!(!cacheable_command("cargo test --locked --offline", true));
    assert!(!cacheable_command("cargo +1.98.1 fmt --all --check", false));
    assert!(!cacheable_command(
        "cargo +1.98.1 nextest run --locked --all-targets",
        true
    ));
}

#[test]
fn tree_fingerprint_covers_untracked_bytes_and_modes() {
    let tree = tempfile::tempdir().unwrap();
    fs::write(tree.path().join("tracked"), "same").unwrap();
    let first = fingerprint(tree.path(), "safe", "image-policy-deps", None, "repo-base").unwrap();
    fs::write(tree.path().join("untracked"), "input").unwrap();
    let second = fingerprint(tree.path(), "safe", "image-policy-deps", None, "repo-base").unwrap();
    assert_ne!(first, second);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(
            tree.path().join("tracked"),
            fs::Permissions::from_mode(0o755),
        )
        .unwrap();
        assert_ne!(
            second,
            fingerprint(tree.path(), "safe", "image-policy-deps", None, "repo-base").unwrap()
        );
    }
}

#[test]
fn receipt_corruption_fails_closed() {
    let directory = tempfile::tempdir().unwrap();
    save(directory.path(), "fingerprint".into(), "passed".into()).unwrap();
    assert_eq!(
        load(directory.path(), "fingerprint").as_deref(),
        Some("passed")
    );
    let key = lower_hex(&Sha256::digest(b"fingerprint"));
    fs::write(
        directory
            .path()
            .join("verification-checkpoints")
            .join(format!("{key}.json")),
        b"{}",
    )
    .unwrap();
    assert!(load(directory.path(), "fingerprint").is_none());
}

#[test]
fn over_budget_input_is_noncacheable() {
    let tree = tempfile::tempdir().unwrap();
    let file = tree.path().join("large-input");
    fs::write(&file, b"data").unwrap();
    let mut hash = Sha256::new();
    let mut budget = FingerprintBudget {
        remaining_bytes: 3,
        remaining_entries: 1,
    };
    assert!(hash_file(&mut hash, &file, &mut budget).is_err());
}

#[cfg(unix)]
#[test]
fn save_rejects_symlink_checkpoint_directory_without_chmodding_target() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let root = tempfile::tempdir().unwrap();
    let target = tempfile::tempdir().unwrap();
    fs::set_permissions(target.path(), fs::Permissions::from_mode(0o755)).unwrap();
    symlink(target.path(), root.path().join("verification-checkpoints")).unwrap();

    assert!(save(root.path(), "fingerprint".into(), "passed".into()).is_err());
    assert_eq!(
        fs::metadata(target.path()).unwrap().permissions().mode() & 0o777,
        0o755
    );
}
