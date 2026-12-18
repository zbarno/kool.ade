use super::*;

#[path = "archive_pause.rs"]
mod archive_pause;

fn tracker() -> (tempfile::TempDir, Tracker) {
    let directory = tempfile::tempdir().unwrap();
    let tracker = Tracker::load(directory.path()).unwrap();
    (directory, tracker)
}

fn report(summary: &str, remaining: &[&str], verification: &[&str]) -> Report {
    Report {
        status: ReportStatus::Blocked,
        blocker_disposition: BlockerDisposition::MachineRepair,
        summary: summary.into(),
        acceptance_criteria: Vec::new(),
        verification: verification.iter().map(|item| (*item).into()).collect(),
        remaining: remaining.iter().map(|item| (*item).into()).collect(),
        human_choices: Vec::new(),
    }
}

#[test]
fn unchanged_workspace_remaining_and_verification_detect_repeat_without_summary() {
    let (_directory, mut tracker) = tracker();
    let first = report("first summary", &["Implement path A"], &["cargo test a"]);
    let changed_summary = report(
        "different untrusted summary",
        &["Implement path A"],
        &["cargo test a"],
    );

    assert!(!tracker.observe("workspace-1", &first).unwrap().exact_repeat);
    let observation = tracker.observe("workspace-1", &changed_summary).unwrap();
    assert!(observation.exact_repeat);
    assert!(observation.change_strategy);
    assert!(!observation.pause);
}

#[test]
fn each_changed_checkpoint_input_resets_the_repeat_signal() {
    let (_directory, mut tracker) = tracker();
    let baseline = report("ignored", &["Implement path A"], &["cargo test a"]);
    assert!(
        !tracker
            .observe("workspace-1", &baseline)
            .unwrap()
            .exact_repeat
    );

    let changed_workspace = report("ignored", &["Implement path A"], &["cargo test a"]);
    assert!(
        !tracker
            .observe("workspace-2", &changed_workspace)
            .unwrap()
            .exact_repeat
    );

    let changed_remaining = report("ignored", &["Implement path B"], &["cargo test a"]);
    assert!(
        !tracker
            .observe("workspace-2", &changed_remaining)
            .unwrap()
            .exact_repeat
    );

    let changed_verification = report("ignored", &["Implement path B"], &["cargo test b"]);
    assert!(
        !tracker
            .observe("workspace-2", &changed_verification)
            .unwrap()
            .exact_repeat
    );
    assert!(
        tracker
            .observe("workspace-2", &changed_verification)
            .unwrap()
            .exact_repeat
    );
}

#[test]
fn legitimate_external_blockers_do_not_enter_machine_repair_tracking() {
    let (_directory, mut tracker) = tracker();
    let machine = report("ignored", &["Implement path A"], &["cargo test a"]);
    assert!(
        !tracker
            .observe("workspace-1", &machine)
            .unwrap()
            .exact_repeat
    );

    let mut external = report("permission unavailable", &["Operator action"], &[]);
    external.blocker_disposition = BlockerDisposition::HumanAction;
    assert!(
        !tracker
            .observe("workspace-1", &external)
            .unwrap()
            .exact_repeat
    );
    assert!(
        !tracker
            .observe("workspace-1", &machine)
            .unwrap()
            .exact_repeat
    );
}

#[test]
fn repeated_checkpoint_survives_tracker_reload() {
    let directory = tempfile::tempdir().unwrap();
    let report = report("ignored summary", &["Implement path A"], &["cargo test a"]);
    let mut first = Tracker::load(directory.path()).unwrap();
    assert!(!first.observe("workspace-1", &report).unwrap().exact_repeat);
    drop(first);

    let mut resumed = Tracker::load(directory.path()).unwrap();
    let observation = resumed.observe("workspace-1", &report).unwrap();
    assert!(observation.exact_repeat);
    assert!(observation.change_strategy);
    assert!(!observation.pause);
    assert!(resumed.strategy_pending());
    resumed.mark_strategy_applied().unwrap();
    assert!(resumed.observe("workspace-1", &report).unwrap().pause);
}

#[test]
fn paraphrase_triggers_strategy_then_unchanged_workspace_pauses_across_reload() {
    let directory = tempfile::tempdir().unwrap();
    let mut first = Tracker::load(directory.path()).unwrap();
    let original = report("blocked", &["Implement tests"], &["check one", "check two"]);
    assert!(
        !first
            .observe("same-tree", &original)
            .unwrap()
            .change_strategy
    );
    let paraphrase = report(
        "still blocked",
        &["Add implementer coverage"],
        &["check one"],
    );
    let strategy = first.observe("same-tree", &paraphrase).unwrap();
    assert!(strategy.change_strategy);
    assert!(!strategy.pause);
    assert!(first.strategy_pending());
    first.mark_strategy_applied().unwrap();
    drop(first);

    let mut resumed = Tracker::load(directory.path()).unwrap();
    let continued = report(
        "attempted correction",
        &["Tests remain"],
        &["focused check"],
    );
    let pause = resumed.observe("same-tree", &continued).unwrap();
    assert!(!pause.change_strategy);
    assert!(pause.pause);
}

#[test]
fn requested_strategy_remains_pending_until_dispatch_is_recorded() {
    let directory = tempfile::tempdir().unwrap();
    let mut tracker = Tracker::load(directory.path()).unwrap();
    let report = report("blocked", &["Implement tests"], &[]);
    tracker.observe("same-tree", &report).unwrap();
    tracker.observe("same-tree", &report).unwrap();
    drop(tracker);

    let mut resumed = Tracker::load(directory.path()).unwrap();
    assert!(resumed.strategy_pending());
    assert!(!resumed.observe("same-tree", &report).unwrap().pause);
    assert!(resumed.strategy_pending());
    resumed.mark_strategy_applied().unwrap();
    assert!(resumed.observe("same-tree", &report).unwrap().pause);
}

#[test]
fn previously_applied_strategy_checkpoint_migrates_as_requested() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("machine-repair-no-progress.json");
    fs::write(
            path,
            r#"{"workspace_fingerprint":"same-tree","remaining":["Implement tests"],"verification":[],"strategy_applied":true}"#,
        )
        .unwrap();

    let mut resumed = Tracker::load(directory.path()).unwrap();
    let report = report("still blocked", &["Add tests"], &["focused check"]);
    assert!(resumed.observe("same-tree", &report).unwrap().pause);
}

#[test]
fn pause_keeps_bounded_redacted_context_and_allows_explicit_resume() {
    let (_directory, mut tracker) = tracker();
    let error = pause_after_correction(
        &mut tracker,
        Observation {
            pause: true,
            ..Observation::default()
        },
        "remaining item",
        "latest failure https://person:secret@example.test/",
        "latest correction history",
    )
    .unwrap()
    .unwrap();
    let failure = error
        .downcast_ref::<crate::core::implementation::status::FailureCause>()
        .unwrap();
    assert!(error.to_string().contains(
        "Machine repair paused after its application-directed strategy left the workspace unchanged."
    ));

    assert_eq!(
        failure.0.recovery,
        crate::core::implementation::status::RecoveryDisposition::ExplicitResume
    );
    let context = failure.0.resume_context.as_deref().unwrap();
    assert!(context.contains("remaining item"));
    assert!(context.contains("latest correction history"));
    assert!(!context.contains("secret"));
    assert!(context.len() <= 4_000);
}

#[test]
fn meaningful_workspace_edit_resets_strategy_and_pause_state() {
    let directory = tempfile::tempdir().unwrap();
    let mut tracker = Tracker::load(directory.path()).unwrap();
    let report = report("blocked", &["Implement tests"], &[]);
    assert!(
        !tracker
            .observe("before-edit", &report)
            .unwrap()
            .change_strategy
    );
    assert!(
        tracker
            .observe("before-edit", &report)
            .unwrap()
            .change_strategy
    );
    tracker.mark_strategy_applied().unwrap();
    let pause = tracker.observe("before-edit", &report).unwrap();
    assert!(pause.pause);
    assert!(!pause.change_strategy);
    let edited = tracker.observe("after-edit", &report).unwrap();
    assert!(!edited.change_strategy);
    assert!(!edited.pause);
}

#[test]
fn repeated_typed_archive_failure_tracks_command_across_fixture_edits_and_strategy() {
    let (_directory, mut tracker) = tracker();
    let report = report("blocked", &["Implement tests"], &["cargo test fixture"]);
    let signal = || {
        Some(
            crate::harness::execution_security::ImplementationStageOutArchiveFailure {
                command_sha256: [7; 32],
            },
        )
    };

    assert!(
        !tracker
            .observe_with_stage_out_failure("tree-1", &report, signal())
            .unwrap()
            .change_strategy
    );
    assert!(
        tracker
            .observe_with_stage_out_failure("tree-2", &report, signal())
            .unwrap()
            .change_strategy
    );
    assert!(tracker.strategy_pending());
    tracker.mark_strategy_applied().unwrap();
    let repeated = tracker
        .observe_with_stage_out_failure("tree-3", &report, signal())
        .unwrap();
    assert!(repeated.pause);
    assert!(!repeated.change_strategy);
}

#[test]
fn different_or_missing_archive_signal_does_not_repeat_across_changed_fingerprints() {
    let (_directory, mut tracker) = tracker();
    let report = report("blocked", &["Implement tests"], &["cargo test fixture"]);
    let signal = |byte| {
        Some(
            crate::harness::execution_security::ImplementationStageOutArchiveFailure {
                command_sha256: [byte; 32],
            },
        )
    };
    tracker
        .observe_with_stage_out_failure("tree-1", &report, signal(1))
        .unwrap();
    assert!(
        !tracker
            .observe_with_stage_out_failure("tree-2", &report, signal(2))
            .unwrap()
            .change_strategy
    );
    assert!(
        !tracker
            .observe_with_stage_out_failure("tree-3", &report, None)
            .unwrap()
            .pause
    );
    assert!(
        !tracker
            .observe_with_stage_out_failure("tree-4", &report, signal(1))
            .unwrap()
            .change_strategy
    );
}
