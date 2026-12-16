use super::*;
use std::sync::atomic::Ordering;

/// Production boundary: exercises `verify_in_session` wiring for report-scratch
/// receipts and integrated verification without a task-checkpoint input. Unit
/// identity tests cannot prove these callers keep their separate gates. The
/// fixture uses one temporary Git checkout and fake local backend (small setup);
/// it requires Git CLI but no Docker or network service.
#[test]
fn scratch_receipts_and_integration_verification_remain_destination_sensitive() {
    let runner = runner();
    let tree = tempfile::tempdir().unwrap();
    let receipts = tempfile::tempdir().unwrap();
    fs::write(
        tree.path().join("Cargo.toml"),
        "[package]\nname='fixture'\nversion='0.1.0'\n",
    )
    .unwrap();
    init_git_repo(tree.path());
    let original_destination = "a".repeat(40);
    let advanced_destination = "b".repeat(40);
    let task_context = "report scratch context";
    let scratch_command = "cargo check --locked --offline --tests";

    let (session, first_calls) =
        crate::execution::session::verification_checkpoint_test_session_with_destination_sha(
            &original_destination,
        );
    let workspace = session.workspace().clone();
    let scratch_input = || VerificationRunInput {
        cwd: tree.path(),
        command: scratch_command,
        workspace: &workspace,
        cache_context: None,
        receipt_dir: Some(receipts.path()),
        task_context: Some(task_context),
        checkpoint_input: Some(super::super::super::CheckpointInput {
            receipt_dir: receipts.path(),
            task_context,
            require_existing_checkpoint: false,
            report_scratch: true,
        }),
        profile: crate::execution::docker::images::RuntimeProfile::Rust,
    };
    let scratch_first = runner.verify_in_session(session, scratch_input()).unwrap();
    assert!(!scratch_first.reused);
    assert_eq!(first_calls.load(Ordering::SeqCst), 1);

    let (session, advanced_calls) =
        crate::execution::session::verification_checkpoint_test_session_with_destination_sha(
            &advanced_destination,
        );
    let scratch_advanced = runner.verify_in_session(session, scratch_input()).unwrap();
    assert!(!scratch_advanced.reused);
    assert_eq!(advanced_calls.load(Ordering::SeqCst), 1);

    let integration_command = "cargo +1.98.1 fmt --all --check";
    let (session, integration_calls) =
        crate::execution::session::verification_checkpoint_test_session_with_destination_sha(
            &advanced_destination,
        );
    let integration = runner
        .verify_in_session(
            session,
            VerificationRunInput {
                cwd: tree.path(),
                command: integration_command,
                workspace: &workspace,
                cache_context: None,
                receipt_dir: None,
                task_context: None,
                checkpoint_input: None,
                profile: crate::execution::docker::images::RuntimeProfile::Rust,
            },
        )
        .unwrap();
    assert!(!integration.reused);
    assert_eq!(integration_calls.load(Ordering::SeqCst), 1);
}
