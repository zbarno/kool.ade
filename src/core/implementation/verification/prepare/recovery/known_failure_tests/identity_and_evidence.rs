use super::*;

#[test]
fn changed_binding_revision_task_or_command_discards_stale_failure_and_runs_checks() {
    for (binding, revision, command, task_uid) in [
        (
            "other-binding",
            "revision-fixture",
            REQUIRED_NEXTEST,
            Some("task-fixture"),
        ),
        (
            "binding-fixture",
            "other-revision",
            REQUIRED_NEXTEST,
            Some("task-fixture"),
        ),
        (
            "binding-fixture",
            "revision-fixture",
            "cargo test --doc",
            Some("task-fixture"),
        ),
        (
            "binding-fixture",
            "revision-fixture",
            REQUIRED_NEXTEST,
            Some("other-task"),
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        record(dir.path());
        let task_uid = task_uid.map(str::to_owned);
        let candidate_commands = vec![REQUIRED_NEXTEST.to_owned()];
        let identity = Identity {
            task_uid: task_uid.as_deref(),
            candidate_binding: binding,
            source_revision: revision,
            candidate_commands: &candidate_commands,
            command,
        };
        assert!(consume_for_submission(dir.path(), &identity, None).is_none());
        assert!(
            consume(
                dir.path(),
                "binding-fixture",
                "revision-fixture",
                REQUIRED_NEXTEST,
            )
            .is_none()
        );
    }
}

#[test]
fn only_typed_exit_100_for_exact_required_nextest_creates_guard() {
    let dir = tempfile::tempdir().unwrap();
    let task_uid = Some("task-fixture".to_owned());
    for error in [
        anyhow::Error::msg(
            crate::core::implementation::runner::VerificationCommandFailed {
                code: 1,
                detail: "assertion failed".into(),
            },
        ),
        anyhow::anyhow!("test output says FAIL and exit 100"),
    ] {
        record_exit_100(
            dir.path(),
            task_uid.as_deref(),
            &candidate("binding-fixture", "revision-fixture"),
            REQUIRED_NEXTEST,
            &error,
        );
        assert!(
            consume(
                dir.path(),
                "binding-fixture",
                "revision-fixture",
                REQUIRED_NEXTEST,
            )
            .is_none()
        );
    }
    let typed = anyhow::Error::msg(
        crate::core::implementation::runner::VerificationCommandFailed {
            code: 100,
            detail: "assertion failed".into(),
        },
    );
    record_exit_100(
        dir.path(),
        task_uid.as_deref(),
        &candidate("binding-fixture", "revision-fixture"),
        "cargo test --doc",
        &typed,
    );
    assert!(
        consume(
            dir.path(),
            "binding-fixture",
            "revision-fixture",
            REQUIRED_NEXTEST,
        )
        .is_none()
    );
}

#[test]
fn malformed_optional_record_fails_open_to_mandatory_verification() {
    let dir = tempfile::tempdir().unwrap();
    storage::write(&dir.path().join(NAME), b"not-json").unwrap();
    assert!(
        consume(
            dir.path(),
            "binding-fixture",
            "revision-fixture",
            REQUIRED_NEXTEST,
        )
        .is_none()
    );
}

#[test]
fn failure_excerpt_redacts_before_selecting_panic_and_fail_context() {
    let excerpt = failure_excerpt(
        "compile noise\nmore compile noise\nFAIL fixture\nthread 'fixture' panicked at src/lib.rs:2\nhttps://synthetic:secret@example.test/\nassertion failed",
    );
    assert!(excerpt.contains("FAIL fixture"));
    assert!(excerpt.contains("panicked at"));
    assert!(!excerpt.contains("compile noise"));
    assert!(!excerpt.contains("secret"));
}
