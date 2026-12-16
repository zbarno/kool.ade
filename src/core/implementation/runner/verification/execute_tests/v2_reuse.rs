use super::*;
use sha2::{Digest, Sha256};
use std::sync::atomic::Ordering;

/// Production boundary: verifies v2 receipt lookup and post-load binding through
/// `verify_in_session`; fingerprint unit tests alone cannot prove a receipt
/// selected for one destination remains bound to it after destination changes.
/// Uses one temporary Git repo and three fake sessions (small setup); requires
/// Git CLI but no Docker or network.
#[test]
fn v2_fallback_revalidates_the_full_identity_across_destination_changes() {
    let runner = runner();
    let tree = tempfile::tempdir().unwrap();
    let receipts = tempfile::tempdir().unwrap();
    fs::write(
        tree.path().join("Cargo.toml"),
        "[package]\nname='fixture'\nversion='0.1.0'\n",
    )
    .unwrap();
    init_git_repo(tree.path());
    let destination_a = "a".repeat(40);
    let destination_b = "b".repeat(40);
    let command = "cargo +1.98.1 fmt --all --check";
    let task_context = "v2 destination binding";

    let (session_a, _) =
        crate::execution::session::verification_checkpoint_test_session_with_destination_sha(
            &destination_a,
        );
    let workspace = session_a.workspace().clone();
    let identity_a = session_a.verification_checkpoint_identity(command).unwrap();
    let fingerprint_a = crate::core::implementation::verification::checkpoint::fingerprint(
        tree.path(),
        command,
        &identity_a,
        None,
        task_context,
    )
    .unwrap();
    let (session_b, _) =
        crate::execution::session::verification_checkpoint_test_session_with_destination_sha(
            &destination_b,
        );
    let identity_b = session_b.verification_checkpoint_identity(command).unwrap();
    let fingerprint_b = crate::core::implementation::verification::checkpoint::fingerprint(
        tree.path(),
        command,
        &identity_b,
        None,
        task_context,
    )
    .unwrap();
    write_v2_receipt(receipts.path(), &fingerprint_a, &fingerprint_a);
    write_v2_receipt(receipts.path(), &fingerprint_b, &fingerprint_b);

    let input = || VerificationRunInput {
        cwd: tree.path(),
        command,
        workspace: &workspace,
        cache_context: None,
        receipt_dir: Some(receipts.path()),
        task_context: Some(task_context),
        checkpoint_input: Some(super::super::super::CheckpointInput {
            receipt_dir: receipts.path(),
            task_context,
            require_existing_checkpoint: false,
            report_scratch: false,
        }),
        profile: crate::execution::docker::images::RuntimeProfile::Rust,
    };

    let (session_a, calls_a) =
        crate::execution::session::verification_checkpoint_test_session_with_destination_sha(
            &destination_a,
        );
    let result_a = runner.verify_in_session(session_a, input()).unwrap();
    assert!(result_a.reused);
    assert_eq!(calls_a.load(Ordering::SeqCst), 0);

    let (session_b, calls_b) =
        crate::execution::session::verification_checkpoint_test_session_with_destination_sha(
            &destination_b,
        );
    let result_b = runner.verify_in_session(session_b, input()).unwrap();
    assert!(result_b.reused);
    assert_eq!(calls_b.load(Ordering::SeqCst), 0);

    // Simulate a stale v2 entry at A's lookup key that carries B's recorded
    // fingerprint. The loader must reject it and dispatch A's command.
    write_v2_receipt(receipts.path(), &fingerprint_a, &fingerprint_b);
    let (session_a, calls_after_return) =
        crate::execution::session::verification_checkpoint_test_session_with_destination_sha(
            &destination_a,
        );
    let returned_to_a = runner.verify_in_session(session_a, input()).unwrap();
    assert!(!returned_to_a.reused);
    assert_eq!(calls_after_return.load(Ordering::SeqCst), 1);
}

fn write_v2_receipt(directory: &std::path::Path, key_fingerprint: &str, receipt_fingerprint: &str) {
    use std::fmt::Write as _;

    let checkpoint_dir = directory.join("verification-checkpoints");
    fs::create_dir_all(&checkpoint_dir).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&checkpoint_dir, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let output = "legacy success";
    let output_sha256 = Sha256::digest(output.as_bytes());
    let mut output_digest = String::new();
    for byte in output_sha256 {
        write!(&mut output_digest, "{byte:02x}").unwrap();
    }
    let receipt = serde_json::json!({
        "version": 2,
        "status": "passed",
        "fingerprint": receipt_fingerprint,
        "output": output,
        "output_sha256": output_digest,
    });
    let key_digest = Sha256::digest(key_fingerprint.as_bytes());
    let mut key = String::new();
    for byte in key_digest {
        write!(&mut key, "{byte:02x}").unwrap();
    }
    let path = checkpoint_dir.join(format!("{key}.json"));
    fs::write(&path, serde_json::to_vec(&receipt).unwrap()).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
    }
}
