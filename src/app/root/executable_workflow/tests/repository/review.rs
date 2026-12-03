use super::*;

pub(super) fn confirm_reviewed_plan(
    app: &mut KooladeApp,
    feature_id: &str,
    assignment: &feature::Assignment,
    plan_digest: &str,
    draft_calls: &AtomicUsize,
) {
    let key = assignment.key;
    let execution = assignment.execution;
    // The native lifecycle fixture adopts the proposal, records readiness, explicitly
    // confirms the revised snapshot, and persists a separate reviewer verdict.
    let Screen::Connected(project) = &mut app.screen else {
        unreachable!()
    };
    let markdown = crate::artifacts::product_docs::current_document(
        &assignment.store,
        &format!("feature:{feature_id}"),
    )
    .unwrap()
    .unwrap();
    // The reviewer fixture starts after a readiness turn. Its Ready document is
    // synthetic input; the fixture persists actual adoption, readiness and receipts.
    let identity = crate::domain::ArtifactIdentity::from_markdown(&markdown)
        .unwrap()
        .unwrap();
    let markdown = crate::domain::ChangeMetadata::write_markdown(
        &markdown,
        &identity,
        crate::domain::ChangeStatus::Ready,
    )
    .unwrap();
    crate::core::lifecycle::test_support::approve_and_review_feature(
        &assignment.store,
        &mut project.state.workflow,
        feature_id,
        &markdown,
    )
    .unwrap();
    project.state = crate::core::state::PlannerState::load_with_store(
        &project.state.repo_root,
        &assignment.store,
    )
    .unwrap();
    assert!(
        !crate::core::workflow::feature_approved(
            &assignment.store,
            &project.state.workflow,
            feature_id
        ),
        "native review alone cannot release legacy implementation dispatch"
    );
    until(app, |s| {
        matches!(s, PlanningStage::AwaitingPlanApproval { .. })
    });
    let history = WorkflowJournal::open(&assignment.store, key, execution)
        .unwrap()
        .read()
        .unwrap();
    let approved = history
        .iter()
        .find_map(|e| match &e.transition {
            Transition::PlanReviewed {
                subject, evidence, ..
            } if subject == plan_digest => Some(evidence),
            _ => None,
        })
        .expect("independent review of this workflow's generated proposal");
    assert_ne!(approved.sha256, plan_digest);
    assert!(
        feature::reviewed_presentation(&assignment.store, key, execution, &approved.sha256)
            .unwrap()
            .contains("Improve the project outline")
    );
    assert!(
        feature::approve(
            &assignment.store,
            key,
            execution,
            "approve_plan",
            plan_digest
        )
        .is_err()
    );
    use crate::ui::Surface;
    app.approve_workflow_plan(key, execution, "approve_plan", &approved.sha256)
        .unwrap();
    until(app, |s| matches!(s, PlanningStage::PlanApproved));
    assert!(
        app.approve_workflow_plan(key, execution, "approve_plan", &approved.sha256)
            .is_err()
    );
    assert!(crate::core::workflow::feature_approved(
        &assignment.store,
        &crate::artifacts::task_docs::load_workflow(&assignment.store).unwrap(),
        feature_id
    ));
    let journal = WorkflowJournal::open(&assignment.store, key, execution).unwrap();
    let history = journal.read().unwrap();
    assert!(matches!(
        history.last().unwrap().transition,
        Transition::Completed
    ));
    assert_eq!(
        history
            .iter()
            .filter(|e| matches!(e.transition, Transition::PlanApprovalRecorded { .. }))
            .count(),
        1
    );
    assert_eq!(draft_calls.load(Ordering::SeqCst), 2);
}
