use super::*;

#[test]
fn repeated_typed_rejection_changes_strategy_once_then_pauses() {
    let mut tracker = Tracker::default();
    let failure = "missing checklist item: 2";
    assert!(!tracker.observe("revision-1", Some(failure)).change_strategy);
    let repeat = tracker.observe("revision-1", Some(failure));
    assert!(repeat.change_strategy);
    assert!(!repeat.pause);
    tracker.mark_strategy_applied();
    let after_strategy = tracker.observe("revision-1", Some(failure));
    assert!(after_strategy.pause);
    assert!(!after_strategy.change_strategy);
}

#[test]
fn changed_revision_and_unrelated_outcomes_reset_tracking() {
    let mut tracker = Tracker::default();
    let failure = "missing checklist item: 2";
    tracker.observe("revision-1", Some(failure));
    assert!(!tracker.observe("revision-2", Some(failure)).change_strategy);
    assert!(!tracker.observe("revision-2", None).pause);
    assert!(!tracker.observe("revision-2", Some(failure)).change_strategy);
}
