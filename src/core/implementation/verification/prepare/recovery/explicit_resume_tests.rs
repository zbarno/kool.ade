use super::*;
use crate::core::implementation::{BlockerDisposition, Report, ReportStatus};
use std::fs;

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
fn explicit_deadline_resume_rearms_only_the_uncheckpointed_allowlisted_gate() {
    let dir = tempfile::tempdir().unwrap();
    let binding = "j".repeat(64);
    let completed = "cargo +1.98.1 fmt --all --check";
    let in_flight = "cargo +1.98.1 nextest run --locked --all-targets --no-fail-fast";
    let mut candidate = AcceptedCandidate::new(
        binding.clone(),
        "revision-1".into(),
        report(),
        vec![completed.into(), in_flight.into()],
    )
    .unwrap();
    candidate
        .before_check(dir.path(), completed, "revision-1")
        .unwrap();
    candidate
        .completed(
            dir.path(),
            completed,
            "passed",
            Some("exec-1".into()),
            Some("revision-1".into()),
        )
        .unwrap();
    candidate
        .before_check(dir.path(), in_flight, "revision-1")
        .unwrap();

    assert!(arm_explicit_deadline_resume(dir.path()).unwrap());
    let mut resumed = AcceptedCandidate::load(dir.path(), &binding, "revision-1")
        .unwrap()
        .unwrap();
    let not_application_owned = std::collections::BTreeSet::new();
    assert!(
        consume_explicit_deadline_resume(&mut resumed, dir.path(), &not_application_owned).is_err()
    );
    let application_owned = std::collections::BTreeSet::from([in_flight.to_owned()]);
    let intent_path = dir
        .path()
        .join("verification-recovery/explicit-deadline-resume.json");
    let approved_intent = storage::read(&intent_path, 4096).unwrap().unwrap();
    assert!(
        consume_explicit_deadline_resume(&mut resumed, dir.path(), &application_owned).unwrap()
    );
    storage::write(&intent_path, &approved_intent).unwrap();
    assert!(
        consume_explicit_deadline_resume(&mut resumed, dir.path(), &application_owned).unwrap()
    );
    assert!(storage::read(&intent_path, 4096).unwrap().is_none());
    assert_eq!(resumed.completed.len(), 1);
    assert_eq!(resumed.completed[0].command, completed);
    assert!(resumed.in_flight.is_none());
    assert_eq!(
        resumed
            .before_check(dir.path(), in_flight, "revision-1")
            .unwrap(),
        (false, true)
    );
}

#[test]
fn explicit_resume_accepts_cacheable_offline_rust_receipts_but_rejects_unlisted_plan_items() {
    let dir = tempfile::tempdir().unwrap();
    let binding = "m".repeat(64);
    let fmt = "cargo +1.98.1 fmt --all --check";
    let check = "cargo check --locked --offline --tests";
    let test = "cargo test --locked --offline --lib parser::tests::accepts_input";
    let in_flight = "cargo +1.98.1 nextest run --locked --all-targets --no-fail-fast";
    let mut candidate = AcceptedCandidate::new(
        binding.clone(),
        "revision-1".into(),
        report(),
        vec![fmt.into(), check.into(), test.into(), in_flight.into()],
    )
    .unwrap();
    for command in [fmt, check, test] {
        candidate
            .before_check(dir.path(), command, "revision-1")
            .unwrap();
        candidate
            .completed(dir.path(), command, "passed", None, None)
            .unwrap();
    }
    candidate
        .before_check(dir.path(), in_flight, "revision-1")
        .unwrap();
    assert!(arm_explicit_deadline_resume(dir.path()).unwrap());

    let arbitrary_dir = tempfile::tempdir().unwrap();
    let mut arbitrary = AcceptedCandidate::new(
        binding,
        "revision-1".into(),
        report(),
        vec!["sh -c echo-not-allowed".into(), in_flight.into()],
    )
    .unwrap();
    arbitrary
        .before_check(arbitrary_dir.path(), "sh -c echo-not-allowed", "revision-1")
        .unwrap();
    arbitrary
        .completed(
            arbitrary_dir.path(),
            "sh -c echo-not-allowed",
            "passed",
            None,
            None,
        )
        .unwrap();
    arbitrary
        .before_check(arbitrary_dir.path(), in_flight, "revision-1")
        .unwrap();
    assert!(!arm_explicit_deadline_resume(arbitrary_dir.path()).unwrap());
}

#[test]
fn explicit_deadline_resume_rejects_arbitrary_commands_and_stale_intents() {
    let dir = tempfile::tempdir().unwrap();
    let binding = "k".repeat(64);
    let command = "cargo test --all";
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
    assert!(!arm_explicit_deadline_resume(dir.path()).unwrap());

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
    assert!(arm_explicit_deadline_resume(dir.path()).unwrap());
    let candidate_path = dir
        .path()
        .join("verification-recovery/accepted-report.json");
    let mut bytes = fs::read(&candidate_path).unwrap();
    bytes.push(b' ');
    fs::write(candidate_path, bytes).unwrap();
    let mut resumed = AcceptedCandidate::load(dir.path(), &binding, "revision-1")
        .unwrap()
        .unwrap();
    let application_owned = std::collections::BTreeSet::from([command.to_owned()]);
    assert!(
        consume_explicit_deadline_resume(&mut resumed, dir.path(), &application_owned).is_err()
    );
    assert!(resumed.in_flight.is_some());
}
