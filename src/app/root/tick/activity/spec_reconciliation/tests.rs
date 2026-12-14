use super::*;

#[test]
fn same_spec_retry_requires_the_exact_size_preflight_blocker() {
    let (app, _, ids, _) = crate::app::root::spec_reconciliation::test_support::fixture(1);
    let crate::app::root::Screen::Connected(project) = &app.screen else {
        unreachable!()
    };
    let mut task = LifecycleStore::new(&project.state.planning_store)
        .load_task(&ids[0])
        .unwrap();
    let reason = "approved-plan evidence exceeds the SpecReconciler prompt limit";
    task.spec_reconciliation_blocker = Some(reason.into());
    task.spec_reconciliation_proposal_sha256 = Some(hash_text(reason));
    task.spec_reconciliation_proposal_json = None;
    assert!(exact_retryable_preflight(&task));

    task.spec_reconciliation_proposal_json = Some("{\"deltas\":[]}".into());
    assert!(!exact_retryable_preflight(&task));
    task.spec_reconciliation_proposal_json = None;
    task.spec_reconciliation_proposal_sha256 = Some("0".repeat(64));
    assert!(!exact_retryable_preflight(&task));
    task.spec_reconciliation_proposal_sha256 = Some(hash_text(reason));
    task.spec_reconciliation_blocker = Some("provider request failed".into());
    assert!(!exact_retryable_preflight(&task));
}

#[test]
fn legacy_schema_envelope_retry_uses_raw_exact_error_digest_once() {
    let (app, _, ids, _) = crate::app::root::spec_reconciliation::test_support::fixture(1);
    let crate::app::root::Screen::Connected(project) = &app.screen else {
        unreachable!()
    };
    let mut task = LifecycleStore::new(&project.state.planning_store)
        .load_task(&ids[0])
        .unwrap();
    let raw = LEGACY_SCHEMA_ENVELOPE_ERROR;
    task.spec_reconciliation_blocker = Some(format!("SpecReconciler did not complete: {raw}"));
    task.spec_reconciliation_proposal_sha256 = Some(hash_text(raw));
    task.spec_reconciliation_proposal_json = None;
    assert!(exact_retryable_preflight(&task));

    task.spec_reconciliation_proposal_json = Some("{\"deltas\":[]}".into());
    assert!(!exact_retryable_preflight(&task));
    task.spec_reconciliation_proposal_json = None;

    for altered in [
        "unknown field `schema_version`, expected `deltas` at line 2 column 19",
        "prefix unknown field `schema_version`, expected `deltas` at line 2 column 18",
        "unknown field `schema_version`, expected `deltas`",
    ] {
        task.spec_reconciliation_blocker =
            Some(format!("SpecReconciler did not complete: {altered}"));
        task.spec_reconciliation_proposal_sha256 = Some(hash_text(altered));
        assert!(!exact_retryable_preflight(&task));
    }

    task.spec_reconciliation_blocker = Some(format!(
        "SpecReconciler schema-envelope recovery already attempted: {raw}"
    ));
    task.spec_reconciliation_proposal_sha256 = Some(hash_text(raw));
    assert!(!exact_retryable_preflight(&task));
}

#[test]
fn identical_code_review_disposition_errors_are_queued_once() {
    let mut app = crate::app::root::board_tests::fixture();
    let crate::app::root::Screen::Connected(project) = &mut app.screen else {
        unreachable!()
    };
    project.activity.pending.clear();
    let message = "Task task:synthetic code-review dispositions could not be checked before specification reconciliation: store unavailable";

    queue_pending_once(project, message.into());
    queue_pending_once(project, message.into());

    assert_eq!(project.activity.pending, [message]);
}
