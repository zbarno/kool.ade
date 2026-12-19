use super::*;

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
