use super::*;

#[test]
fn repeated_archive_pause_after_workspace_changes_has_distinct_message() {
    let (_directory, mut tracker) = tracker();
    let report = report("blocked", &["Implement tests"], &["cargo test fixture"]);
    let signal = || {
        Some(
            crate::harness::execution_security::ImplementationStageOutArchiveFailure {
                command_sha256: [9; 32],
            },
        )
    };

    assert!(
        !tracker
            .observe_with_stage_out_failure("tree-1", &report, signal())
            .unwrap()
            .pause
    );
    assert!(
        tracker
            .observe_with_stage_out_failure("tree-2", &report, signal())
            .unwrap()
            .change_strategy
    );
    tracker.mark_strategy_applied().unwrap();
    let observation = tracker
        .observe_with_stage_out_failure("tree-3", &report, signal())
        .unwrap();
    assert!(observation.pause);
    assert!(observation.changed_workspace_archive_pause);

    let error =
        pause_after_correction(&mut tracker, observation, "remaining", "failure", "history")
            .unwrap()
            .unwrap();
    assert!(error.to_string().contains(
        "Machine repair paused after repeated workspace archive synchronization failures."
    ));
}
