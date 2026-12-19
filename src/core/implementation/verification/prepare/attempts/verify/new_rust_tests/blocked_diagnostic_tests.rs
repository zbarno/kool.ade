use super::*;
use std::{
    path::Path,
    process::Command,
    sync::{Arc, atomic::AtomicBool, mpsc},
    time::{Duration, Instant},
};

const DECISION_UID: &str = "00000000-0000-4000-8000-000000000011";

fn runner() -> Runner {
    let (progress, _updates) = mpsc::channel();
    Runner {
        gh: "gh".into(),
        runtime_config_source: None,
        deadline: Instant::now() + Duration::from_secs(30),
        cancel: Arc::new(AtomicBool::new(false)),
        progress,
        authorization_verifier: None,
    }
}

fn repair(head: &str) -> crate::core::implementation::ManagerRepairContextV1 {
    crate::core::implementation::ManagerRepairContextV1 {
        work_id: "00000000-0000-4000-8000-000000000020".into(),
        task_uid: "00000000-0000-4000-8000-000000000021".into(),
        finding_id: "synthetic-finding".into(),
        finding_fingerprint: None,
        reviewed_subject_hash: "a".repeat(64),
        reviewed_head_sha: head.to_owned(),
        evidence_ref: format!("code-review-finding:{}", "b".repeat(24)),
        manager_reason: "Synthetic authorized repair context.".into(),
        finding_record: "Synthetic finding record.".into(),
        reviewed_receipt_binding: None,
        code_review_findings: Vec::new(),
    }
}

fn blocked_report(evidence: &[&str]) -> Report {
    Report {
        status: crate::core::implementation::ReportStatus::Blocked,
        blocker_disposition: crate::core::implementation::BlockerDisposition::MachineRepair,
        summary: "Synthetic blocked report.".into(),
        acceptance_criteria: evidence
            .iter()
            .map(|evidence| crate::core::implementation::report::Criterion {
                criterion: "Synthetic checklist item".into(),
                evidence: (*evidence).into(),
            })
            .collect(),
        verification: vec!["cargo test --no-run".into()],
        remaining: vec!["Run the required regression suite.".into()],
        human_choices: Vec::new(),
    }
}

#[test]
fn cited_binding_accepts_qualified_names_and_inspects_the_parsed_leaf() {
    let evidence = format!(
        "direction_item={DECISION_UID}/1 changed-path=src/repair.rs new-test=repair::loads_state. qualified test evidence is specific"
    );
    let report = blocked_report(&[&evidence]);
    assert_eq!(
        cited_binding(&report, DECISION_UID, 1),
        Some(("src/repair.rs".into(), "loads_state".into()))
    );

    let invalid = format!(
        "direction_item={DECISION_UID}/1 changed-path=src/repair.rs new-test=repair::::loads_state qualified test evidence is specific"
    );
    assert!(cited_binding(&blocked_report(&[&invalid]), DECISION_UID, 1).is_none());
}

#[test]
fn cited_binding_accepts_wrapped_fields_without_counting_them_as_prose() {
    let valid = format!(
        "direction_item={DECISION_UID}/1 `changed-path=src/repair.rs` `new-test=repair::loads_state`. specific regression evidence"
    );
    assert_eq!(
        cited_binding(&blocked_report(&[&valid]), DECISION_UID, 1),
        Some(("src/repair.rs".into(), "loads_state".into()))
    );

    let fields_only = format!(
        "direction_item={DECISION_UID}/1 `changed-path=src/repair.rs` `new-test=repair::loads_state`"
    );
    assert!(cited_binding(&blocked_report(&[&fields_only]), DECISION_UID, 1).is_none());

    let malformed = format!(
        "direction_item={DECISION_UID}/1 `changed-path=src/repair.rs `new-test=repair::loads_state` specific regression evidence"
    );
    assert!(cited_binding(&blocked_report(&[&malformed]), DECISION_UID, 1).is_none());
}

#[path = "blocked_report_repair_tests.rs"]
mod production_flow;
#[path = "required_source_gate_tests.rs"]
mod required_source_gate_tests;

fn git(repo: &Path, args: &[&str]) {
    let output = Command::new("git")
        .args(args)
        .current_dir(repo)
        .output()
        .expect("run local Git fixture command");
    assert!(
        output.status.success(),
        "git {} failed: {}",
        args.join(" "),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn reviewed_fixture() -> (tempfile::TempDir, String) {
    let fixture = tempfile::tempdir().unwrap();
    let repo = fixture.path();
    std::fs::create_dir_all(repo.join("src")).unwrap();
    std::fs::create_dir_all(repo.join("tests")).unwrap();
    git(repo, &["init", "-q"]);
    git(repo, &["config", "user.name", "Synthetic Test"]);
    git(
        repo,
        &[
            "config",
            "user.email",
            "synthetic-test@users.noreply.github.com",
        ],
    );
    std::fs::write(repo.join("src/primary.rs"), "pub fn primary() {}\n").unwrap();
    std::fs::write(repo.join("src/fixture.rs"), "pub fn fixture() {}\n").unwrap();
    std::fs::write(repo.join("tests/fixture.rs"), "// reviewed fixture\n").unwrap();
    git(repo, &["add", "src", "tests"]);
    git(repo, &["commit", "-q", "-m", "synthetic reviewed head"]);
    let head = String::from_utf8(
        Command::new("git")
            .args(["rev-parse", "HEAD"])
            .current_dir(repo)
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap()
    .trim()
    .to_owned();
    (fixture, head)
}

fn direction(text: &str) -> crate::core::planning_work::TaskDecisionRecordV1 {
    crate::core::implementation::repair_checklist::tests::direction(text)
}

/// Production boundary: the application correction detail compares the
/// authorized repair's working source with its exact reviewed Git head, while
/// retaining report markers as untrusted evidence. A parser unit test cannot
/// prove Git path scoping, untouched production sources, or the unchanged
/// checklist rejection gate. Setup is a small local Git fixture; Git is the
/// only external dependency, with no Docker, network, or verification command.
#[test]
fn fixture_only_change_reports_untouched_source_and_keeps_test_gate_rejection() {
    let (fixture, head) = reviewed_fixture();
    let repo = fixture.path();
    std::fs::write(repo.join("src/fixture.rs"), "// changed fixture only\n").unwrap();
    let direction = direction(
        "require-new-rust-tests repair-checklist item-1 require-source-change=src/primary.rs require-new-rust-test=primary_regression repair item-2 add focused recovery coverage",
    );
    let report = blocked_report(&[
        &format!(
            "direction_item={DECISION_UID}/1 changed-path=src/primary.rs new-test=primary_regression test evidence describes behavior"
        ),
        &format!("direction_item={DECISION_UID}/2 deferred cargo test --locked"),
    ]);
    let repair = repair(&head);
    let diagnostic = blocked_report_diagnostic(
        &report,
        Some(&repair),
        Some("00000000-0000-4000-8000-000000000010"),
        Some(&direction),
        Some(DECISION_UID),
        repo,
        &runner(),
    )
    .unwrap();
    assert!(diagnostic.contains("Item 1: src/primary.rs unchanged"));
    assert!(diagnostic.contains(
        "Item 1: required source src/primary.rs is unchanged or inconclusive against the reviewed head."
    ));
    assert!(diagnostic.contains(
        "Item 1: required new test primary_regression is absent or unsupported by its cited changed source."
    ));
    assert!(
        diagnostic
            .contains("Item 1: cited path src/primary.rs unchanged; new-test binding rejected")
    );
    assert!(
        diagnostic
            .contains("Item 2: exact cited changed-path/new-test binding is absent or invalid")
    );
    assert!(diagnostic.contains("Source matches and compile-only checks are not passing tests"));
    assert!(!diagnostic.contains("deferred cargo test"));
    assert!(
        crate::core::implementation::verification::prepare::attempts::new_rust_test_gate::validate_before_checks(
            &report,
            &repair,
            Some(&direction),
            Some(DECISION_UID),
            repo,
            &runner(),
        )
        .is_err()
    );
}

/// Production boundary: a source match must be new in the active repair and
/// absent from the reviewed tree. Parser unit tests cannot prove commit-tree
/// novelty. Setup is a temporary local Git repository; Git is the only
/// external dependency, with no Docker, network, or verification command.
#[test]
fn changed_source_supports_only_its_exact_new_test_binding() {
    let (fixture, head) = reviewed_fixture();
    let repo = fixture.path();
    std::fs::write(
        repo.join("src/changed.rs"),
        "#[test]\nfn repair_regression() { assert_eq!(2, 2); }\n",
    )
    .unwrap();
    let direction = direction(
        "require-new-rust-tests repair-checklist item-1 repair src/primary.rs item-2 retain recovery behavior",
    );
    let report = blocked_report(&[
        &format!(
            "direction_item={DECISION_UID}/1 changed-path=src/changed.rs new-test=repair_regression the changed test covers the regression"
        ),
        &format!("direction_item={DECISION_UID}/2 deferred cargo test --locked"),
    ]);
    let diagnostic = blocked_report_diagnostic(
        &report,
        Some(&repair(&head)),
        Some("00000000-0000-4000-8000-000000000010"),
        Some(&direction),
        Some(DECISION_UID),
        repo,
        &runner(),
    )
    .unwrap();
    assert!(diagnostic.contains("Item 1: exact cited binding is supported by changed source"));
    assert!(diagnostic.contains("Item 1: src/primary.rs unchanged (context only)"));
    assert!(diagnostic.contains("Source matches and compile-only checks are not passing tests"));
}

/// Production boundary: opt-in and latest-decision checks must short-circuit
/// before repository inspection. Unit setup uses only temporary directories;
/// it needs no Git, Docker, network, or verification command.
#[test]
fn audit_is_omitted_without_opt_in_or_for_a_stale_direction() {
    let fixture = tempfile::tempdir().unwrap();
    let report = blocked_report(&[]);
    let repair = repair(&"b".repeat(40));
    let opted_out = direction("repair-checklist item-1 one item-2 two");
    assert!(
        blocked_report_diagnostic(
            &report,
            Some(&repair),
            Some("00000000-0000-4000-8000-000000000010"),
            Some(&opted_out),
            Some(DECISION_UID),
            fixture.path(),
            &runner(),
        )
        .is_none()
    );
    let opted_in = direction("require-new-rust-tests repair-checklist item-1 one item-2 two");
    assert!(
        blocked_report_diagnostic(
            &report,
            Some(&repair),
            Some("00000000-0000-4000-8000-000000000010"),
            Some(&opted_in),
            Some("00000000-0000-4000-8000-000000000099"),
            fixture.path(),
            &runner(),
        )
        .is_none()
    );
    let foreign_lifecycle_uid = "00000000-0000-4000-8000-000000000099";
    assert!(
        blocked_report_diagnostic(
            &report,
            Some(&repair),
            Some(foreign_lifecycle_uid),
            Some(&opted_in),
            Some(DECISION_UID),
            fixture.path(),
            &runner(),
        )
        .is_none()
    );
}

/// Production boundary: hostile direction references are rejected before
/// becoming output paths, and non-machine reports do not enter this audit.
/// A parser-only unit test cannot prove that behavior at the application
/// boundary. The local Git fixture uses Git only, with no Docker, network, or
/// verification command.
#[test]
fn hostile_and_non_machine_reports_do_not_echo_or_probe_report_paths() {
    let (fixture, head) = reviewed_fixture();
    let report = blocked_report(&[&format!(
        "direction_item={DECISION_UID}/1 changed-path=src/hostile=private.rs new-test=hostile_regression this cited regression evidence is synthetic"
    )]);
    let repair = repair(&head);
    let direction = direction(
        "require-new-rust-tests repair-checklist item-1 ../../private.rs item-2 src/hostile=private.rs",
    );
    let diagnostic = blocked_report_diagnostic(
        &report,
        Some(&repair),
        Some("00000000-0000-4000-8000-000000000010"),
        Some(&direction),
        Some(DECISION_UID),
        fixture.path(),
        &runner(),
    )
    .unwrap();
    assert!(!diagnostic.contains("private.rs"));
    assert!(!diagnostic.contains("hostile.rs"));
    assert!(!diagnostic.contains("hostile=private.rs"));
    let mut non_machine = blocked_report(&[]);
    non_machine.blocker_disposition = crate::core::implementation::BlockerDisposition::HumanAction;
    assert!(
        blocked_report_diagnostic(
            &non_machine,
            Some(&repair),
            Some("00000000-0000-4000-8000-000000000010"),
            Some(&direction),
            Some(DECISION_UID),
            fixture.path(),
            &runner(),
        )
        .is_none()
    );
}
