use super::*;
#[path = "known_failure_tests/identity_and_evidence.rs"]
mod identity_and_evidence;

fn candidate_with_plan(binding: &str, revision: &str, commands: &[&str]) -> AcceptedCandidate {
    let report = crate::core::implementation::Report {
        status: crate::core::implementation::ReportStatus::Complete,
        blocker_disposition: crate::core::implementation::BlockerDisposition::None,
        summary: "synthetic complete report".into(),
        acceptance_criteria: Vec::new(),
        verification: commands.iter().map(|command| (*command).into()).collect(),
        remaining: Vec::new(),
        human_choices: Vec::new(),
    };
    AcceptedCandidate::new(
        binding.into(),
        revision.into(),
        report,
        commands.iter().map(|command| (*command).into()).collect(),
    )
    .unwrap()
}

fn candidate(binding: &str, revision: &str) -> AcceptedCandidate {
    candidate_with_plan(binding, revision, &[REQUIRED_NEXTEST])
}

fn record(dir: &Path) {
    let error = anyhow::Error::msg(
        crate::core::implementation::runner::VerificationCommandFailed {
            code: 100,
            detail: "compile prefix\nFAIL [1.0s] fixture::panic_in_test\nthread 'fixture::panic_in_test' panicked at src/lib.rs:4:5\nassertion failed: left == right".into(),
        },
    );
    record_exit_100(
        dir,
        Some("task-fixture"),
        &candidate("binding-fixture", "revision-fixture"),
        REQUIRED_NEXTEST,
        &error,
    );
}

fn consume(dir: &Path, binding: &str, revision: &str, command: &str) -> Option<Feedback> {
    consume_for_submission(
        dir,
        &Identity {
            task_uid: Some("task-fixture"),
            candidate_binding: binding,
            source_revision: revision,
            candidate_commands: &[REQUIRED_NEXTEST.into()],
            command,
        },
        None,
    )
}

#[test]
fn matching_resubmission_gets_one_corrective_feedback_then_intentional_retry_runs_checks() {
    let dir = tempfile::tempdir().unwrap();
    record(dir.path());
    let candidate = candidate("binding-fixture", "revision-fixture");
    let task_uid = Some("task-fixture".to_owned());

    let feedback = corrective_feedback(dir.path(), task_uid.as_deref(), &candidate, None).unwrap();
    assert!(feedback.detail.contains("code 100"));
    assert!(
        feedback
            .detail
            .contains("does not establish that an assertion failed")
    );
    assert!(
        feedback
            .detail
            .contains("FAIL [1.0s] fixture::panic_in_test")
    );
    assert!(!feedback.detail.contains("compile prefix"));

    confirm_feedback_delivery(dir.path(), Some(feedback.id.as_str()));
    // After delivery, the next accepted submission proceeds to full verification.
    assert!(
        corrective_feedback(
            dir.path(),
            task_uid.as_deref(),
            &candidate,
            Some(feedback.id.as_str()),
        )
        .is_none()
    );
}

#[test]
fn incomplete_report_does_not_consume_guard_for_later_complete_resubmission() {
    let dir = tempfile::tempdir().unwrap();
    record(dir.path());
    let task_uid = Some("task-fixture".to_owned());
    let mut candidate = candidate("binding-fixture", "revision-fixture");
    candidate.report.status = crate::core::implementation::ReportStatus::Blocked;
    assert!(corrective_feedback(dir.path(), task_uid.as_deref(), &candidate, None).is_none());
    candidate.report.status = crate::core::implementation::ReportStatus::Complete;
    assert!(corrective_feedback(dir.path(), task_uid.as_deref(), &candidate, None).is_some());
}

#[test]
fn changed_accepted_report_plan_does_not_receive_old_failure_feedback() {
    let dir = tempfile::tempdir().unwrap();
    record(dir.path());
    let task_uid = Some("task-fixture".to_owned());
    let required = [
        "cargo +1.98.1 fmt --all --check".to_owned(),
        REQUIRED_NEXTEST.to_owned(),
        "cargo +1.98.1 test --locked --doc".to_owned(),
        "cargo +1.98.1 clippy --locked --all-targets -- -D warnings".to_owned(),
    ];
    let plan = crate::core::implementation::verification::plan_commands(
        dir.path(),
        &["cargo +1.98.1 test --locked --offline --lib focused".into()],
        &required,
        &[],
    )
    .unwrap();
    assert!(required.iter().all(|gate| plan.commands.contains(gate)));
    let command_refs = plan.commands.iter().map(String::as_str).collect::<Vec<_>>();
    let changed_plan = candidate_with_plan("binding-fixture", "revision-fixture", &command_refs);
    assert!(corrective_feedback(dir.path(), task_uid.as_deref(), &changed_plan, None).is_none());
    assert!(
        corrective_feedback(
            dir.path(),
            task_uid.as_deref(),
            &candidate("binding-fixture", "revision-fixture"),
            None,
        )
        .is_none()
    );
}

#[test]
fn expired_or_transient_dispatch_keeps_pending_guard_until_successful_delivery() {
    let dir = tempfile::tempdir().unwrap();
    record(dir.path());
    assert!(
        consume(
            dir.path(),
            "binding-fixture",
            "revision-fixture",
            REQUIRED_NEXTEST,
        )
        .is_some()
    );

    // A pre-dispatch expiry or transient provider error does not confirm delivery.
    assert!(
        consume(
            dir.path(),
            "binding-fixture",
            "revision-fixture",
            REQUIRED_NEXTEST,
        )
        .is_some()
    );
    confirm_feedback_delivery(dir.path(), None);
    let feedback = consume(
        dir.path(),
        "binding-fixture",
        "revision-fixture",
        REQUIRED_NEXTEST,
    )
    .unwrap();
    confirm_feedback_delivery(dir.path(), Some(feedback.id.as_str()));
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
fn explicit_operator_retry_clears_only_the_optional_guard() {
    let dir = tempfile::tempdir().unwrap();
    record(dir.path());
    clear_for_explicit_retry(dir.path());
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
