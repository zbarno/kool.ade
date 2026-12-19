use super::*;

#[test]
fn repeated_typed_rejection_changes_strategy_once_then_pauses() {
    let mut tracker = Tracker::default();
    let failure = "missing checklist item: 2";
    assert!(!tracker.observe(Some(failure)).change_strategy);
    let repeat = tracker.observe(Some(failure));
    assert!(repeat.change_strategy);
    assert!(!repeat.pause);
    tracker.mark_strategy_applied();
    let after_strategy = tracker.observe(Some(failure));
    assert!(after_strategy.pause);
    assert!(!after_strategy.change_strategy);
}

#[test]
fn identical_typed_rejection_repeats_across_revisions_and_interleaved_failures() {
    let mut tracker = Tracker::default();
    let failure_a = "failure A";
    assert!(!tracker.observe(Some(failure_a)).change_strategy);
    assert!(!tracker.observe(Some("failure B")).change_strategy);

    // The workspace revision changed, but this exact validator detail did not.
    let repeated_a = tracker.observe(Some(failure_a));
    assert!(repeated_a.change_strategy);
    tracker.mark_strategy_applied();

    let repeated_b = tracker.observe(Some("failure B"));
    assert!(repeated_b.change_strategy);
    tracker.mark_strategy_applied();
    assert!(tracker.observe(Some(failure_a)).pause);
    assert!(tracker.observe(Some("failure B")).pause);
}

#[test]
fn undelivered_strategy_never_causes_a_pause() {
    let mut tracker = Tracker::default();
    let failure = "missing checklist item: 2";
    assert!(!tracker.observe(Some(failure)).change_strategy);
    assert!(tracker.observe(Some(failure)).change_strategy);
    let repeated_without_delivery = tracker.observe(Some(failure));
    assert!(repeated_without_delivery.change_strategy);
    assert!(!repeated_without_delivery.pause);

    tracker.mark_strategy_applied();
    assert!(tracker.observe(Some(failure)).pause);
}

#[test]
fn unrelated_outcomes_reset_history_and_pending_strategy() {
    let mut tracker = Tracker::default();
    let failure = "missing checklist item: 2";
    tracker.observe(Some(failure));
    assert!(tracker.observe(Some(failure)).change_strategy);

    assert!(!tracker.observe(None).pause);
    assert!(!tracker.observe(Some(failure)).change_strategy);
    assert!(tracker.observe(Some(failure)).change_strategy);
}

#[test]
fn history_is_bounded_to_recent_distinct_failures() {
    let mut tracker = Tracker::default();
    let oldest = "failure 0";
    tracker.observe(Some(oldest));
    for index in 1..=RECENT_FAILURE_LIMIT {
        tracker.observe(Some(&format!("failure {index}")));
    }
    assert!(!tracker.observe(Some(oldest)).change_strategy);
}
