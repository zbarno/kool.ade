use super::*;
use std::fs;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

fn runner() -> Runner {
    let (progress, _updates) = std::sync::mpsc::channel();
    Runner {
        gh: "gh".into(),
        runtime_config_source: None,
        deadline: std::time::Instant::now() + Duration::from_secs(10),
        cancel: Arc::new(AtomicBool::new(false)),
        progress,
        authorization_verifier: None,
    }
}

fn init_git_repo(path: &std::path::Path) {
    for args in [
        vec!["init", "-q"],
        vec!["config", "user.name", "Verification Fixture"],
        vec![
            "config",
            "user.email",
            "verification-fixture@users.noreply.github.com",
        ],
        vec!["add", "Cargo.toml"],
        vec!["commit", "-q", "-m", "fixture"],
    ] {
        let output = std::process::Command::new("git")
            .args(&args)
            .current_dir(path)
            .output()
            .unwrap();
        assert!(output.status.success(), "git {} failed", args.join(" "));
    }
}

/// Production checkpoint boundary: this invokes the same authorization,
/// full fingerprint (including granted ignored config), receipt lookup and
/// command path used after local session setup.
/// A fake execution backend supplies a successful result; the verification
/// executor bypass mock is deliberately not installed. This proves receipt
/// reuse with a temporary repository clone (small setup); Git is required, but
/// Docker and network access are not. Docker lifecycle remains covered by
/// execution backend tests.
#[test]
fn successful_checkpoint_is_skipped_until_verification_input_changes() {
    let mut runner = runner();
    let fixture = tempfile::tempdir().unwrap();
    let home = fixture.path().join("home");
    fs::create_dir_all(&home).unwrap();
    let _home = crate::test_support::KooladeHomeGuard::set(&home);
    let source = fixture.path().join("source");
    fs::create_dir_all(&source).unwrap();
    let task_parent = home.join("projects/project-1234567890abcdef/task-repositories/fixture");
    fs::create_dir_all(&task_parent).unwrap();
    let tree = task_parent.join("task-1234567890abcdef");
    let receipts = tempfile::tempdir().unwrap();
    fs::write(source.join(".gitignore"), ".env\n").unwrap();
    fs::write(
        source.join("Cargo.toml"),
        "[package]\nname='fixture'\nversion='0.1.0'\n",
    )
    .unwrap();
    fs::write(source.join("src.rs"), "fn main() {}\n").unwrap();
    fs::write(source.join(".env"), "PROFILE=approved-a\n").unwrap();
    init_git_repo(&source);
    for args in [
        vec!["add", ".gitignore"],
        vec!["commit", "-q", "-m", "ignore private config"],
        vec![
            "remote",
            "add",
            "origin",
            "https://example.invalid/fixture.git",
        ],
        vec![
            "clone",
            "--quiet",
            source.to_str().unwrap(),
            tree.to_str().unwrap(),
        ],
    ] {
        let output = std::process::Command::new("git")
            .args(args)
            .current_dir(&source)
            .output()
            .unwrap();
        assert!(output.status.success());
    }
    let output = std::process::Command::new("git")
        .args([
            "remote",
            "set-url",
            "origin",
            "https://example.invalid/fixture.git",
        ])
        .current_dir(&tree)
        .output()
        .unwrap();
    assert!(output.status.success(), "set synthetic clone origin");
    let private_dir = source.join(".git/koolade");
    fs::create_dir_all(&private_dir).unwrap();
    let grant_path = private_dir.join("runtime-config.json");
    fs::write(
        &grant_path,
        serde_json::to_vec(&crate::harness::runtime_config::Grant {
            schema_version: 1,
            source_root: source.canonicalize().unwrap(),
            files: vec![".env".into()],
        })
        .unwrap(),
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&private_dir, fs::Permissions::from_mode(0o700)).unwrap();
        fs::set_permissions(&grant_path, fs::Permissions::from_mode(0o600)).unwrap();
    }
    runner.runtime_config_source = Some(source.clone());
    let original_destination = "a".repeat(40);
    let advanced_destination = "b".repeat(40);
    let (session, calls) =
        crate::execution::session::verification_checkpoint_test_session_with_destination_sha(
            &original_destination,
        );
    let workspace = session.workspace().clone();
    let command = "cargo +1.98.1 fmt --all --check";
    let task_context = "unchanged task approval";
    let identity = session
        .verification_checkpoint_reuse_identity(command, true)
        .expect("derive verification checkpoint identity before dispatch");
    let fingerprint = crate::core::implementation::verification::checkpoint::fingerprint(
        &tree,
        command,
        &identity,
        runner.runtime_config_source.as_deref(),
        task_context,
    )
    .expect("fingerprint fixture inputs before dispatch");
    assert!(!fingerprint.is_empty(), "checkpoint fingerprint is present");
    let input = || VerificationRunInput {
        cwd: &tree,
        command,
        workspace: &workspace,
        cache_context: None,
        receipt_dir: Some(receipts.path()),
        task_context: Some(task_context),
        checkpoint_input: Some(super::super::CheckpointInput {
            receipt_dir: receipts.path(),
            task_context,
            require_existing_checkpoint: false,
            report_scratch: false,
        }),
        profile: crate::execution::docker::images::RuntimeProfile::Rust,
    };

    let first = runner.verify_in_session(session, input()).unwrap();
    assert!(!first.reused);
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    let (session, second_calls) =
        crate::execution::session::verification_checkpoint_test_session_with_destination_sha(
            &advanced_destination,
        );
    // The identity is stable across sessions for the same workspace, image,
    // policy and inputs, matching resume behavior after application restart.
    let second = runner.verify_in_session(session, input()).unwrap();
    assert!(second.reused);
    assert_eq!(
        second_calls.load(Ordering::SeqCst),
        0,
        "cached gate must not dispatch"
    );
    let reused_identity: serde_json::Value =
        serde_json::from_str(second.execution_identity.as_deref().unwrap()).unwrap();
    assert_eq!(
        reused_identity["destination_sha"], original_destination,
        "reused evidence retains its original execution provenance"
    );

    fs::write(source.join(".env"), "PROFILE=approved-b\n").unwrap();
    let (session, config_calls) =
        crate::execution::session::verification_checkpoint_test_session_with_destination_sha(
            &advanced_destination,
        );
    let config_changed = runner.verify_in_session(session, input()).unwrap();
    assert!(!config_changed.reused);
    assert_eq!(config_calls.load(Ordering::SeqCst), 1);

    fs::write(
        tree.join("Cargo.toml"),
        "[package]\nname='fixture'\nversion='0.1.1'\n",
    )
    .unwrap();
    let (session, changed_calls) =
        crate::execution::session::verification_checkpoint_test_session_with_destination_sha(
            &advanced_destination,
        );
    let changed = runner.verify_in_session(session, input()).unwrap();
    assert!(!changed.reused);
    assert_eq!(changed_calls.load(Ordering::SeqCst), 1);
}

#[test]
fn only_typed_retryable_prelaunch_infrastructure_errors_are_retried() {
    use crate::execution::errors::{ExecutionError, ExecutionErrorKind};
    assert!(retryable_prelaunch(&ExecutionError::new(
        ExecutionErrorKind::EnvironmentUnavailable,
        "engine unavailable",
        true,
    )));
    assert!(!retryable_prelaunch(&ExecutionError::new(
        ExecutionErrorKind::PolicyDenied,
        "authorization denied",
        true,
    )));
    assert!(!retryable_prelaunch(&ExecutionError::new(
        ExecutionErrorKind::EnvironmentUnavailable,
        "engine unavailable",
        false,
    )));
}

#[test]
fn interrupted_check_without_a_full_checkpoint_is_not_dispatched_again() {
    let runner = runner();
    let tree = tempfile::tempdir().unwrap();
    let receipts = tempfile::tempdir().unwrap();
    fs::write(
        tree.path().join("Cargo.toml"),
        "[package]\nname='fixture'\nversion='0.1.0'\n",
    )
    .unwrap();
    init_git_repo(tree.path());
    let (session, calls) = crate::execution::session::verification_checkpoint_test_session();
    let workspace = session.workspace().clone();
    let command = "cargo +1.98.1 fmt --all --check";
    let task_context = "accepted task";

    let result = runner.verify_in_session(
        session,
        VerificationRunInput {
            cwd: tree.path(),
            command,
            workspace: &workspace,
            cache_context: None,
            receipt_dir: Some(receipts.path()),
            task_context: Some(task_context),
            checkpoint_input: Some(super::super::CheckpointInput {
                receipt_dir: receipts.path(),
                task_context,
                require_existing_checkpoint: true,
                report_scratch: false,
            }),
            profile: crate::execution::docker::images::RuntimeProfile::Rust,
        },
    );
    let error = match result {
        Err(error) => error,
        Ok(_) => panic!("verification should fail when the checkpoint is missing"),
    };
    assert!(
        error
            .downcast_ref::<super::super::super::VerificationOutcomeUnknown>()
            .is_some()
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[path = "execute_tests/reuse_boundaries.rs"]
mod reuse_boundaries;

#[path = "execute_tests/v2_reuse.rs"]
mod v2_reuse;
