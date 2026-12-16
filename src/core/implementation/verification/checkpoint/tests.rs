use super::*;

#[test]
fn report_checkpoint_context_cannot_match_application_gate_context() {
    let task = r#"{"task_uid":"task-1"}"#;
    assert_ne!(
        namespaced_task_context("report-scratch", task).unwrap(),
        namespaced_task_context("application-gate", task).unwrap()
    );
}

#[test]
fn application_check_tests_receipt_remains_separate_from_report_scratch() {
    let command = "cargo +1.98.1 check --locked --offline --tests";
    assert!(cacheable_command(command, true, false));
    assert!(cacheable_command(command, true, true));
    let tree = tempfile::tempdir().unwrap();
    let task = r#"{"task_uid":"task-1"}"#;
    let application = namespaced_task_context("application-gate", task).unwrap();
    let report = namespaced_task_context("report-scratch", task).unwrap();
    let application_fingerprint = fingerprint(
        tree.path(),
        command,
        "same-execution-identity",
        None,
        &application,
    )
    .unwrap();
    let report_fingerprint = fingerprint(
        tree.path(),
        command,
        "same-execution-identity",
        None,
        &report,
    )
    .unwrap();
    assert_ne!(application_fingerprint, report_fingerprint);
}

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
    ] {
        assert!(
            cacheable_command(command, true, false),
            "rejected exact Rust gate: {command}"
        );
    }
    assert!(!cacheable_command(
        "cargo test --locked --offline",
        true,
        false
    ));
    assert!(!cacheable_command(
        "cargo +1.98.1 test --locked --offline --lib focused -- --ignored",
        true,
        true
    ));
    assert!(!cacheable_command(
        "cargo +1.98.1 fmt --all --check",
        false,
        false
    ));
    assert!(!cacheable_command(
        "cargo +1.98.1 nextest run --locked --all-targets",
        true,
        false
    ));
}

#[test]
fn report_commands_are_checkpointable_only_in_report_scratch_scope() {
    for command in [
        "cargo check --locked --offline --tests",
        "cargo +1.98.1 test --locked --offline --lib module::case_7",
    ] {
        assert!(!cacheable_command(command, true, false));
        assert!(cacheable_command(command, true, true));
    }
    assert!(!cacheable_command(
        "cargo +1.98.1 test --locked --doc",
        true,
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
fn tree_fingerprint_keeps_generated_and_included_source_inputs_relevant() {
    let tree = tempfile::tempdir().unwrap();
    fs::write(tree.path().join("build.rs"), "fn main() {}\n").unwrap();
    fs::write(
        tree.path().join("included.rs"),
        "pub const VALUE: u8 = 1;\n",
    )
    .unwrap();
    let before = fingerprint(tree.path(), "safe", "same-execution", None, "task").unwrap();
    fs::write(
        tree.path().join("included.rs"),
        "pub const VALUE: u8 = 2;\n",
    )
    .unwrap();
    let after_include_edit =
        fingerprint(tree.path(), "safe", "same-execution", None, "task").unwrap();
    assert_ne!(before, after_include_edit);
    fs::write(
        tree.path().join("build.rs"),
        "fn main() { println!(\"rerun\"); }\n",
    )
    .unwrap();
    let after_build_script_edit =
        fingerprint(tree.path(), "safe", "same-execution", None, "task").unwrap();
    assert_ne!(after_include_edit, after_build_script_edit);
}

#[test]
fn receipt_corruption_fails_closed() {
    let directory = tempfile::tempdir().unwrap();
    let identity = r#"{"destination_sha":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}"#;
    save(
        directory.path(),
        "fingerprint".into(),
        identity.into(),
        "passed".into(),
    )
    .unwrap();
    assert_eq!(
        load_v4(directory.path(), "fingerprint", r#"{}"#).map(|receipt| receipt.output),
        Some("passed".into())
    );
    let key = lower_hex(&Sha256::digest(b"fingerprint"));
    let receipt_path = directory
        .path()
        .join("verification-checkpoints")
        .join(format!("{key}.json"));
    let mut receipt: serde_json::Value =
        serde_json::from_slice(&fs::read(&receipt_path).unwrap()).unwrap();
    let recorded_identity: serde_json::Value = serde_json::from_str(
        receipt["execution_identity"]
            .as_str()
            .expect("receipt stores the full identity as serialized JSON"),
    )
    .unwrap();
    assert_eq!(
        recorded_identity["destination_sha"],
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
    );
    assert!(
        load_v4(
            directory.path(),
            "fingerprint",
            r#"{"workspace":"changed"}"#
        )
        .is_none()
    );
    receipt["version"] = serde_json::json!(2);
    fs::write(&receipt_path, serde_json::to_vec(&receipt).unwrap()).unwrap();
    assert!(load_v2(directory.path(), "fingerprint", identity).is_none());
    fs::write(receipt_path, b"{}").unwrap();
    assert!(load_v4(directory.path(), "fingerprint", r#"{}"#).is_none());
}

#[test]
fn version_two_receipt_migrates_only_for_its_full_destination_identity() {
    #[derive(Clone, serde::Serialize)]
    struct LegacyReceipt {
        version: u32,
        status: String,
        fingerprint: String,
        output: String,
        output_sha256: String,
    }

    let tree = tempfile::tempdir().unwrap();
    let directory = tempfile::tempdir().unwrap();
    let command = "cargo +1.98.1 fmt --all --check";
    let task_context = "task approval";
    let original_identity = serde_json::json!({
        "destination_sha": "a".repeat(40),
        "workspace": {"source_sha": "c".repeat(40)},
    });
    let advanced_identity = serde_json::json!({
        "destination_sha": "b".repeat(40),
        "workspace": {"source_sha": "c".repeat(40)},
    });
    let reuse_identity = serde_json::json!({
        "workspace": {"source_sha": "c".repeat(40)},
    });
    let original_full = original_identity.to_string();
    let advanced_full = advanced_identity.to_string();
    let reuse = reuse_identity.to_string();
    let original_fingerprint =
        fingerprint(tree.path(), command, &original_full, None, task_context).unwrap();
    let advanced_fingerprint =
        fingerprint(tree.path(), command, &advanced_full, None, task_context).unwrap();
    let current_fingerprint =
        fingerprint(tree.path(), command, &reuse, None, task_context).unwrap();
    let output = "passed output";
    let old_receipt = LegacyReceipt {
        version: 2,
        status: "passed".into(),
        fingerprint: original_fingerprint.clone(),
        output: output.into(),
        output_sha256: lower_hex(&Sha256::digest(output.as_bytes())),
    };
    let key = lower_hex(&Sha256::digest(original_fingerprint.as_bytes()));
    storage::save(
        directory.path(),
        &key,
        &serde_json::to_vec(&old_receipt).unwrap(),
    )
    .unwrap();

    assert!(load_v4(directory.path(), &current_fingerprint, &reuse).is_none());
    let migrated = load_v2(directory.path(), &original_fingerprint, &original_full)
        .expect("exact full-identity v2 receipt remains reusable");
    assert_eq!(migrated.output, output);
    assert_eq!(migrated.execution_identity, original_full);
    assert!(load_v2(directory.path(), &original_fingerprint, &reuse).is_none());
    assert!(load_v2(directory.path(), &advanced_fingerprint, &advanced_full).is_none());

    let mut invalid_status = old_receipt.clone();
    invalid_status.status = "failed".into();
    let mut invalid_output = old_receipt.clone();
    invalid_output.output_sha256 = "invalid-output-digest".into();
    for invalid in [invalid_status, invalid_output] {
        storage::save(
            directory.path(),
            &key,
            &serde_json::to_vec(&invalid).unwrap(),
        )
        .unwrap();
        assert!(load_v2(directory.path(), &original_fingerprint, &original_full).is_none());
    }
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

    assert!(
        save(
            root.path(),
            "fingerprint".into(),
            "{}".into(),
            "passed".into(),
        )
        .is_err()
    );
    assert_eq!(
        fs::metadata(target.path()).unwrap().permissions().mode() & 0o777,
        0o755
    );
}
