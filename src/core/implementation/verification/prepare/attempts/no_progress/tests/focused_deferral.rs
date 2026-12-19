use super::*;

#[test]
fn applied_strategy_survives_repeated_workspace_changes_with_same_digest() {
    let (_directory, mut tracker) = tracker();
    let report = report("blocked", &["fixture"], &["focused check"]);
    assert!(
        !tracker
            .observe_with_signals("tree-1", &report, None, Some([8; 32]))
            .unwrap()
            .focused_deferral_strategy
    );
    assert!(
        tracker
            .observe_with_signals("tree-2", &report, None, Some([8; 32]))
            .unwrap()
            .focused_deferral_strategy
    );
    tracker.mark_strategy_applied().unwrap();
    assert!(
        !tracker
            .observe_with_signals("tree-3", &report, None, Some([8; 32]))
            .unwrap()
            .focused_deferral_strategy
    );
    assert!(
        !tracker
            .observe_with_signals("tree-4", &report, None, Some([8; 32]))
            .unwrap()
            .focused_deferral_strategy
    );
}

#[test]
fn changed_workspace_and_digest_start_a_corrected_sequence() {
    let (_directory, mut tracker) = tracker();
    let report = report("blocked", &["fixture"], &["focused check"]);
    tracker
        .observe_with_signals("tree-1", &report, None, Some([3; 32]))
        .unwrap();
    assert!(
        tracker
            .observe_with_signals("tree-2", &report, None, Some([3; 32]))
            .unwrap()
            .focused_deferral_strategy
    );
    tracker.mark_strategy_applied().unwrap();

    assert!(
        !tracker
            .observe_with_signals("tree-3", &report, None, Some([4; 32]))
            .unwrap()
            .focused_deferral_strategy
    );
    assert!(
        tracker
            .observe_with_signals("tree-4", &report, None, Some([4; 32]))
            .unwrap()
            .focused_deferral_strategy
    );
}

#[test]
fn repeated_focused_deferral_after_workspace_change_has_accurate_pause_reason() {
    let (_directory, mut tracker) = tracker();
    let report = report("blocked", &["fixture"], &["focused check"]);
    tracker
        .observe_with_signals("tree-1", &report, None, Some([5; 32]))
        .unwrap();
    let requested = tracker
        .observe_with_signals("tree-2", &report, None, Some([5; 32]))
        .unwrap();
    assert!(requested.focused_deferral_strategy);
    tracker.mark_strategy_applied().unwrap();

    let repeated = tracker
        .observe_with_signals("tree-3", &report, None, Some([5; 32]))
        .unwrap();
    assert!(repeated.pause);
    assert!(repeated.repeated_focused_deferral_pause);

    let error = pause_after_correction(&mut tracker, repeated, "remaining", "failure", "history")
        .unwrap()
        .unwrap();
    assert!(error.to_string().contains(
        "Machine repair paused after the same focused test deferral recurred following a workspace change."
    ));
}

#[test]
fn repeated_authenticated_focused_deferral_triggers_once_across_fixture_edits() {
    let (directory, mut tracker) = tracker();
    let first = report("blocked", &["fixture A remains"], &["focused check"]);
    let edited = report("blocked", &["fixture B remains"], &["focused check"]);
    let digest = [31; 32];

    assert!(
        !tracker
            .observe_with_signals("tree-1", &first, None, Some(digest))
            .unwrap()
            .focused_deferral_strategy
    );
    let repeated = tracker
        .observe_with_signals("tree-2", &edited, None, Some(digest))
        .unwrap();
    assert!(repeated.focused_deferral_strategy);
    assert!(continuation_strategy(repeated));
    assert!(!repeated.pause);
    assert!(tracker.strategy_pending());
    drop(tracker);
    let mut tracker = Tracker::load(directory.path()).unwrap();
    assert!(tracker.strategy_pending());
    tracker.mark_strategy_applied().unwrap();

    let third = tracker
        .observe_with_signals("tree-2", &edited, None, Some(digest))
        .unwrap();
    assert!(!third.focused_deferral_strategy);
    assert!(!third.change_strategy);
    assert!(third.pause);
}

#[test]
fn delivered_focused_strategy_pauses_paraphrased_report_after_reload_without_digest() {
    let directory = tempfile::tempdir().unwrap();
    let mut tracker = Tracker::load(directory.path()).unwrap();
    let first = report("blocked", &["Implement tests"], &["focused check"]);
    tracker
        .observe_with_signals("changed-tree", &first, None, Some([41; 32]))
        .unwrap();
    let repeated = tracker
        .observe_with_signals("changed-tree", &first, None, Some([41; 32]))
        .unwrap();
    assert!(repeated.focused_deferral_strategy);
    tracker.mark_strategy_applied().unwrap();
    drop(tracker);

    let mut resumed = Tracker::load(directory.path()).unwrap();
    let paraphrased = report("still blocked", &["Verification remains"], &["check again"]);
    let observation = resumed
        .observe_with_signals("changed-tree", &paraphrased, None, None)
        .unwrap();
    assert!(!observation.change_strategy);
    assert!(observation.pause);
}

#[test]
fn changed_or_absent_focused_deferral_does_not_match_and_clears_sequence() {
    let (_directory, mut tracker) = tracker();
    let report = report("blocked", &["fixture"], &["focused check"]);
    tracker
        .observe_with_signals("tree-1", &report, None, Some([1; 32]))
        .unwrap();
    assert!(
        !tracker
            .observe_with_signals("tree-2", &report, None, Some([2; 32]))
            .unwrap()
            .focused_deferral_strategy
    );
    assert!(
        !tracker
            .observe_with_signals("tree-3", &report, None, None)
            .unwrap()
            .focused_deferral_strategy
    );
    assert!(
        !tracker
            .observe_with_signals("tree-4", &report, None, Some([1; 32]))
            .unwrap()
            .focused_deferral_strategy
    );
}

#[test]
fn intervening_success_or_provider_failure_clears_ephemeral_deferral_match() {
    let (directory, mut tracker) = tracker();
    let report = report("blocked", &["fixture"], &["focused check"]);
    tracker
        .observe_with_signals("tree-1", &report, None, Some([7; 32]))
        .unwrap();
    clear_focused_deferral_sequence(&mut tracker);
    drop(tracker);

    let mut tracker = Tracker::load(directory.path()).unwrap();
    assert!(
        !tracker
            .observe_with_signals("tree-2", &report, None, Some([7; 32]))
            .unwrap()
            .focused_deferral_strategy
    );

    clear_focused_deferral_sequence(&mut tracker);
    assert!(
        !tracker
            .observe_with_signals("tree-3", &report, None, Some([7; 32]))
            .unwrap()
            .focused_deferral_strategy
    );
}

#[test]
fn focused_deferral_sequence_does_not_cross_tracker_sessions() {
    let directory = tempfile::tempdir().unwrap();
    let report = report("blocked", &["fixture"], &["focused check"]);
    let mut first_call = Tracker::load(directory.path()).unwrap();
    first_call
        .observe_with_signals("tree-1", &report, None, Some([9; 32]))
        .unwrap();
    drop(first_call);

    let mut fresh_call = Tracker::load(directory.path()).unwrap();
    assert!(
        !fresh_call
            .observe_with_signals("tree-2", &report, None, Some([9; 32]))
            .unwrap()
            .focused_deferral_strategy
    );
}
