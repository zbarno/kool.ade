use super::disposition_cycle_matches;

#[test]
fn disposition_cycle_must_match_the_active_root_cycle_exactly() {
    let active_cycle = "active-cycle";
    let stale_cycle = "historical-cycle";

    assert!(disposition_cycle_matches(
        Some(active_cycle),
        Some(active_cycle)
    ));
    assert!(!disposition_cycle_matches(None, Some(active_cycle)));
    assert!(!disposition_cycle_matches(
        Some(stale_cycle),
        Some(active_cycle)
    ));
    assert!(disposition_cycle_matches(None, None));
    assert!(!disposition_cycle_matches(Some(stale_cycle), None));
}
