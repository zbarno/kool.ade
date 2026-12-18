use super::*;

#[test]
fn orphaned_resume_intent_without_typed_failure_is_not_reconciled_from_detail_text() {
    let dir = tempfile::tempdir().unwrap();
    let intent_path = dir
        .path()
        .join("verification-recovery/explicit-deadline-resume.json");
    super::storage::write(
        &intent_path,
        br#"{"version":1,"explicit_operator_approval":true,"candidate_sha256":"candidate","consumed_candidate_sha256":"candidate","command":"cargo +1.98.1 nextest run --locked --all-targets --no-fail-fast","execution_id":"missing-execution","cleanup_started":true}"#,
    )
    .unwrap();
    let mut state: crate::core::implementation::Implementation =
        serde_json::from_value(serde_json::json!({
            "ticket":"task.md", "ticket_text":"task", "branch":"topic",
            "base":"main", "base_commit":"abc", "task_repository":"/tmp/task",
            "task_repository_kind":"clone", "status":"verifying",
            "detail":"The detail text claims a terminal failure.", "pr_url":null,
            "verified_head":null
        }))
        .unwrap();

    assert!(super::load_for_dispatch(dir.path(), &mut state, "binding", "revision").is_err());

    assert_eq!(state.detail, "The detail text claims a terminal failure.");
    assert!(super::storage::read(&intent_path, 4096).unwrap().is_some());
}

#[test]
fn manually_removed_candidate_without_durable_cleanup_phase_fails_dispatch_load() {
    let dir = tempfile::tempdir().unwrap();
    AcceptedCandidate::new(
        "a".repeat(64),
        "revision".into(),
        report(),
        vec!["cargo +1.98.1 fmt --all --check".into()],
    )
    .unwrap()
    .save(dir.path())
    .unwrap();
    std::fs::remove_file(dir.path().join(super::candidate::CANDIDATE_NAME)).unwrap();
    let intent_path = dir
        .path()
        .join("verification-recovery/explicit-deadline-resume.json");
    super::storage::write(
        &intent_path,
        br#"{"version":1,"explicit_operator_approval":true,"candidate_sha256":"candidate","consumed_candidate_sha256":"candidate","command":"cargo +1.98.1 nextest run --locked --all-targets --no-fail-fast","execution_id":"missing-execution","cleanup_started":false}"#,
    )
    .unwrap();
    let mut state: crate::core::implementation::Implementation =
        serde_json::from_value(serde_json::json!({
            "ticket":"task.md", "ticket_text":"task", "branch":"topic",
            "base":"main", "base_commit":"abc", "task_repository":"/tmp/task",
            "task_repository_kind":"clone", "status":"verifying",
            "detail":"unchanged", "pr_url":null, "verified_head":null
        }))
        .unwrap();

    assert!(super::load_for_dispatch(dir.path(), &mut state, "binding", "revision").is_err());
    assert_eq!(state.detail, "unchanged");
    assert!(super::explicit_deadline_resume_pending(dir.path()).unwrap());
}

fn report() -> Report {
    Report {
        status: ReportStatus::Complete,
        blocker_disposition: BlockerDisposition::None,
        summary: "Implemented the accepted task.".into(),
        acceptance_criteria: vec![crate::core::implementation::report::Criterion {
            criterion: "The task behavior works".into(),
            evidence: "The focused check passed".into(),
        }],
        verification: vec!["cargo +1.98.1 fmt --all --check".into()],
        remaining: Vec::new(),
        human_choices: Vec::new(),
    }
}

#[test]
fn accepted_candidate_resumes_only_when_its_binding_matches() {
    let dir = tempfile::tempdir().unwrap();
    let binding = "a".repeat(64);
    AcceptedCandidate::new(
        binding.clone(),
        "revision-1".into(),
        report(),
        vec!["cargo +1.98.1 fmt --all --check".into()],
    )
    .unwrap()
    .save(dir.path())
    .unwrap();

    let loaded = AcceptedCandidate::load(dir.path(), &binding, "revision-1")
        .unwrap()
        .unwrap();
    assert_eq!(loaded.report.summary, "Implemented the accepted task.");
    assert!(loaded.in_flight.is_none());
}

#[test]
fn accepted_qa_candidate_preserves_the_original_implementation_identity() {
    let dir = tempfile::tempdir().unwrap();
    let binding = "d".repeat(64);
    let mut candidate = AcceptedCandidate::new(
        binding.clone(),
        "revision-qa".into(),
        report(),
        vec!["cargo +1.98.1 fmt --all --check".into()],
    )
    .unwrap();
    candidate.bind_qa_correction_author(
        "00000000-0000-4000-8000-000000000001".into(),
        "00000000-0000-4000-8000-000000000002".into(),
    );
    candidate.save(dir.path()).unwrap();

    let resumed = AcceptedCandidate::load(dir.path(), &binding, "revision-qa")
        .unwrap()
        .unwrap();
    let author = resumed.qa_correction_author.unwrap();
    assert_eq!(author.execution_id, "00000000-0000-4000-8000-000000000001");
    assert_eq!(author.session_id, "00000000-0000-4000-8000-000000000002");
}

#[test]
fn stale_task_or_approval_binding_discards_the_candidate() {
    let dir = tempfile::tempdir().unwrap();
    let candidate = AcceptedCandidate::new(
        "a".repeat(64),
        "revision-1".into(),
        report(),
        vec!["cargo +1.98.1 fmt --all --check".into()],
    )
    .unwrap();
    candidate.save(dir.path()).unwrap();

    assert!(
        AcceptedCandidate::load(dir.path(), &"b".repeat(64), "revision-1")
            .unwrap()
            .is_none()
    );
    assert!(
        !dir.path()
            .join("verification-recovery/accepted-report.json")
            .exists()
    );
}

#[test]
fn interrupted_in_flight_check_requires_a_success_receipt_before_resume() {
    let dir = tempfile::tempdir().unwrap();
    let binding = "c".repeat(64);
    let mut candidate = AcceptedCandidate::new(
        binding.clone(),
        "revision-1".into(),
        report(),
        vec!["cargo +1.98.1 fmt --all --check".into()],
    )
    .unwrap();
    candidate
        .before_check(dir.path(), "cargo +1.98.1 fmt --all --check", "revision-1")
        .unwrap();

    let mut resumed = AcceptedCandidate::load(dir.path(), &binding, "revision-1")
        .unwrap()
        .unwrap();
    let (require_existing, armed_this_run) = resumed
        .before_check(dir.path(), "cargo +1.98.1 fmt --all --check", "revision-1")
        .unwrap();
    assert!(require_existing);
    assert!(!armed_this_run);
}

#[test]
fn confirmed_terminal_failure_disarms_the_command_armed_by_this_invocation() {
    let dir = tempfile::tempdir().unwrap();
    let binding = "g".repeat(64);
    let command = "cargo +1.98.1 test --locked --doc";
    let mut candidate = AcceptedCandidate::new(
        binding.clone(),
        "revision-1".into(),
        report(),
        vec![command.into()],
    )
    .unwrap();
    candidate
        .before_check(dir.path(), command, "revision-1")
        .unwrap();

    candidate.reset_prelaunch(dir.path(), command).unwrap();

    let resumed = AcceptedCandidate::load(dir.path(), &binding, "revision-1")
        .unwrap()
        .unwrap();
    assert!(!resumed.has_unresolved_marker());
}

#[test]
fn generic_error_or_cancellation_preserves_the_unresolved_command_marker() {
    let dir = tempfile::tempdir().unwrap();
    let binding = "h".repeat(64);
    let command = "cargo +1.98.1 test --locked --doc";
    let mut candidate = AcceptedCandidate::new(
        binding.clone(),
        "revision-1".into(),
        report(),
        vec![command.into()],
    )
    .unwrap();
    candidate
        .before_check(dir.path(), command, "revision-1")
        .unwrap();

    let resumed = AcceptedCandidate::load(dir.path(), &binding, "revision-1")
        .unwrap()
        .unwrap();
    assert_eq!(resumed.in_flight.as_deref(), Some(command));
    assert!(resumed.has_unresolved_marker());
}

#[test]
fn preflight_of_completed_check_does_not_clear_later_unknown_check() {
    let dir = tempfile::tempdir().unwrap();
    let binding = "d".repeat(64);
    let command_a = "cargo +1.98.1 fmt --all --check";
    let command_b = "cargo +1.98.1 test --locked --doc";
    let mut candidate = AcceptedCandidate::new(
        binding.clone(),
        "revision-1".into(),
        report(),
        vec![command_a.into(), command_b.into()],
    )
    .unwrap();
    let (require_existing, armed) = candidate
        .before_check(dir.path(), command_a, "revision-1")
        .unwrap();
    assert!(!require_existing && armed);
    candidate
        .completed(
            dir.path(),
            command_a,
            "passed",
            Some("execution-a".into()),
            Some("revision-1".into()),
        )
        .unwrap();
    let (require_existing, armed) = candidate
        .before_check(dir.path(), command_b, "revision-1")
        .unwrap();
    assert!(!require_existing && armed);

    let mut resumed = AcceptedCandidate::load(dir.path(), &binding, "revision-1")
        .unwrap()
        .unwrap();
    let (require_existing, armed) = resumed
        .before_check(dir.path(), command_a, "revision-1")
        .unwrap();
    assert!(require_existing && !armed);
    if armed {
        resumed.reset_prelaunch(dir.path(), command_a).unwrap();
    }
    assert_eq!(resumed.in_flight.as_deref(), Some(command_b));

    let (require_existing, armed) = resumed
        .before_check(dir.path(), command_b, "revision-1")
        .unwrap();
    assert!(require_existing && !armed);
    resumed
        .completed(
            dir.path(),
            command_a,
            "passed again",
            Some("execution-a2".into()),
            Some("revision-1".into()),
        )
        .unwrap();
    assert_eq!(resumed.in_flight.as_deref(), Some(command_b));
}

#[test]
fn completed_earlier_command_requires_its_checkpoint_while_later_command_is_unknown() {
    let dir = tempfile::tempdir().unwrap();
    let binding = "e".repeat(64);
    let command_a = "cargo +1.98.1 fmt --all --check";
    let command_b = "cargo +1.98.1 test --locked --doc";
    let mut candidate = AcceptedCandidate::new(
        binding.clone(),
        "revision-1".into(),
        report(),
        vec![command_a.into(), command_b.into()],
    )
    .unwrap();
    candidate
        .before_check(dir.path(), command_a, "revision-1")
        .unwrap();
    candidate
        .completed(dir.path(), command_a, "passed", None, None)
        .unwrap();
    candidate
        .before_check(dir.path(), command_b, "revision-1")
        .unwrap();
    let mut resumed = AcceptedCandidate::load(dir.path(), &binding, "revision-1")
        .unwrap()
        .unwrap();

    assert_eq!(
        resumed
            .before_check(dir.path(), command_a, "revision-1")
            .unwrap(),
        (true, false)
    );
    assert_eq!(resumed.in_flight.as_deref(), Some(command_b));
}

#[test]
fn revision_drift_preserves_unresolved_marker_and_cannot_rearm_command() {
    let dir = tempfile::tempdir().unwrap();
    let binding = "f".repeat(64);
    let command = "cargo +1.98.1 fmt --all --check";
    let mut candidate = AcceptedCandidate::new(
        binding.clone(),
        "revision-1".into(),
        report(),
        vec![command.into()],
    )
    .unwrap();
    candidate
        .before_check(dir.path(), command, "revision-1")
        .unwrap();

    let mut resumed = AcceptedCandidate::load(dir.path(), &binding, "revision-2")
        .unwrap()
        .unwrap();
    assert!(resumed.has_unresolved_marker());
    assert!(
        resumed
            .before_check(dir.path(), command, "revision-2")
            .is_err()
    );
    assert!(
        AcceptedCandidate::load(dir.path(), &binding, "revision-1")
            .unwrap()
            .unwrap()
            .has_unresolved_marker()
    );
}

#[test]
fn pending_explicit_intent_keeps_a_cleared_candidate_fail_closed() {
    let candidate = AcceptedCandidate::new(
        "z".repeat(64),
        "revision-1".into(),
        report(),
        vec!["cargo +1.98.1 fmt --all --check".into()],
    )
    .unwrap();
    assert!(!candidate.has_unresolved_marker());
    assert!(candidate_requires_fail_closed(&candidate, true));
    assert!(!candidate_requires_fail_closed(&candidate, false));
}
