use super::*;

pub(in super::super) fn assert_one_shot_authorization_is_not_reused(
    bridge: &crate::harness::resource_bridge::ResourceBridge,
    need: &DependencyNeed,
    prepared: &DependencyRequest,
    fetches: &AtomicUsize,
    updates: &std::sync::mpsc::Receiver<LiveProgress>,
) {
    updates.try_iter().for_each(drop);
    assert_eq!(prepared.decision, DependencyDecision::UserAuthorizeForTask);
    let mut repeated = need.clone();
    repeated.reason = "Correction attempt repeats the same approved restore".into();
    let result = std::thread::scope(|scope| {
        let request = scope.spawn(|| bridge.request_locked_dependency_for_fixture(repeated));
        let reviewing = super::super::super::super::take_dependency_update(updates);
        assert_ne!(
            reviewing.id, prepared.id,
            "new request must get a new identity"
        );
        assert_eq!(reviewing.status, DependencyRequestStatus::ManagerReviewing);
        super::super::super::super::answer(
            &reviewing,
            DependencyDecision::Reject,
            None,
            "This regression check denies a repeated one-shot authorization request.",
        );
        request.join().unwrap()
    });
    assert!(
        result.is_err(),
        "the denied request must be returned as Err"
    );
    assert_eq!(
        fetches.load(Ordering::Relaxed),
        1,
        "a denied repeat does not start another preparation"
    );
}
