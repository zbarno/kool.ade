use super::unclaimed_exhausted_repair;

#[test]
fn idle_recovery_only_selects_unclaimed_exhausted_code_review_repairs() {
    use crate::core::lifecycle::TaskPhase;

    assert!(unclaimed_exhausted_repair(
        TaskPhase::Repairing,
        3,
        false,
        false
    ));
    assert!(!unclaimed_exhausted_repair(
        TaskPhase::Repairing,
        3,
        true,
        false
    ));
    assert!(!unclaimed_exhausted_repair(
        TaskPhase::Repairing,
        2,
        false,
        false
    ));
    assert!(!unclaimed_exhausted_repair(
        TaskPhase::Running,
        3,
        false,
        false
    ));
    assert!(!unclaimed_exhausted_repair(
        TaskPhase::Repairing,
        3,
        false,
        true
    ));
}
