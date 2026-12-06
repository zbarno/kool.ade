//! Exercise a new native planning approval and activate a replacement without reusing prior tasks.
use super::*;
use crate::core::executable_workflow::PlanningRun;

pub(super) fn activate(
    mut app: KooladeApp,
    predecessor: DefinitionKey,
    execution: Uuid,
    run: PlanningRun,
    paused: &[crate::core::executable_workflow::ObservedEvent],
) {
    let plan = super::super::NATIVE_PLAN.replace(
        "Add phase headings and verify navigation with the existing outline test.",
        "Add phase headings and a dedicated regression test for the final heading.",
    );
    assert_ne!(plan, super::super::NATIVE_PLAN);
    app.task_harness = Some(Box::new(super::super::Drafter {
        calls: Arc::new(AtomicUsize::new(0)),
        plan,
        release: None,
    }));
    until(&mut app, |stage| {
        matches!(stage, PlanningStage::NativePlanReview { .. })
    });
    let Screen::Connected(project) = &mut app.screen else {
        unreachable!()
    };
    let current_store = project.state.planning_store.clone();
    let store = &current_store;
    let work = load_one(store, predecessor.task_intent).unwrap();
    let feature_id = work.feature_id.unwrap();
    let logical_id = format!("feature:{feature_id}");
    let markdown = crate::artifacts::product_docs::current_document(store, &logical_id)
        .unwrap()
        .unwrap();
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
        store,
        &mut project.state.workflow,
        &feature_id,
        &markdown,
    )
    .unwrap();
    project.state =
        crate::core::state::PlannerState::load_with_store(&project.state.repo_root, store).unwrap();
    until(&mut app, |stage| {
        matches!(stage, PlanningStage::AwaitingPlanApproval { .. })
    });
    let binding = load_one(store, predecessor.task_intent)
        .unwrap()
        .planning_workflow
        .unwrap();
    let PlanningStage::AwaitingPlanApproval { node, subject } = binding.stage.clone() else {
        unreachable!()
    };
    let (planning, plan_execution) =
        binding.phase_run(predecessor.task_intent, SourceFile::Planning);
    assert_eq!(plan_execution, run.execution);
    app.approve_workflow_plan(planning, plan_execution, &node, &subject)
        .unwrap();
    until(&mut app, |stage| *stage == PlanningStage::PlanApproved);

    let calls = Arc::new(AtomicUsize::new(0));
    app.task_harness = Some(Box::new(Author(calls.clone())));
    app.request_workflow_revision(
        predecessor,
        execution,
        "Implement the newly approved regression test.",
    )
    .unwrap();
    let limit = Instant::now() + Duration::from_secs(45);
    let preview = loop {
        let Screen::Connected(project) = &mut app.screen else {
            unreachable!()
        };
        project.activity.planning_workflow.next_tick = None;
        advance(project, &mut app.task_harness);
        if project.activity.planning_workflow.worker.is_none() {
            break app
                .workflow_revision_preview(predecessor, execution)
                .unwrap()
                .unwrap();
        }
        assert!(Instant::now() < limit, "replacement author did not finish");
        std::thread::sleep(Duration::from_millis(30));
    };
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(preview.plan_changed);
    assert!(preview.git_assignment_changed);
    assert!(preview.changes.affected_prior_nodes.contains("decompose"));
    assert!(preview.task_graph_reuse.is_none());
    app.approve_workflow_revision(predecessor, execution, &preview.subject)
        .unwrap();
    let mut reopened = board_tests::restart_fixture(app);
    let Screen::Connected(project) = &mut reopened.screen else {
        unreachable!()
    };
    let reopened_store = project.state.planning_store.clone();
    let store = &reopened_store;
    project.planning_work = crate::core::planning_work::load(store).unwrap();
    assert!(scheduling::next(project).is_none());
    let current = load_one(store, predecessor.task_intent).unwrap();
    let binding = current.planning_workflow.as_ref().unwrap();
    assert_eq!(binding.approved_planning_run, Some(run));
    assert!(binding.pending_planning_run.is_none());
    let (replacement, replacement_execution) =
        binding.phase_run(predecessor.task_intent, SourceFile::Implementation);
    assert_eq!(replacement.version, preview.version);
    assert_eq!(replacement_execution, preview.execution);
    assert!(!control::dispatch_allowed(store, &current).unwrap());
    let input = feature::implementation_input(store, replacement, replacement_execution).unwrap();
    assert_eq!(input.snapshot.content_hash, subject);
    assert_eq!(input.planning_execution, run.execution);
    assert_eq!(input.git_intent.source_ref, "fixture-replacement");
    assert_eq!(input.git_intent.destination_ref, "fixture-replacement");
    assert_eq!(current.git_intents["root"], input.git_intent);
    assert_eq!(
        binding.git_intent_revision.as_ref(),
        Some(&input.git_intent.approval_revision)
    );
    let history = reopened.workflow_history(predecessor, execution).unwrap();
    assert_eq!(
        serde_json::to_vec(&history[..paused.len()]).unwrap(),
        serde_json::to_vec(paused).unwrap()
    );
    assert!(matches!(
        history.last().unwrap().transition,
        Transition::Superseded { replacement_execution: target, .. } if target == replacement_execution
    ));

    let active_history = reopened
        .workflow_history(replacement, replacement_execution)
        .unwrap();
    reopened
        .request_workflow_replan(
            replacement,
            replacement_execution,
            "Try a different outline.",
        )
        .unwrap();
    let pending = load_one(store, predecessor.task_intent).unwrap();
    assert!(
        pending
            .planning_workflow
            .unwrap()
            .pending_planning_run
            .is_some()
    );
    reopened
        .discard_workflow_replan(replacement, replacement_execution)
        .unwrap();
    let restored = load_one(store, predecessor.task_intent).unwrap();
    assert_eq!(restored.planning_workflow, current.planning_workflow);
    assert_eq!(restored.feature_id, current.feature_id);
    assert_eq!(restored.feature_uid, current.feature_uid);
    assert_eq!(restored.git_intents, current.git_intents);
    assert_eq!(restored.status, current.status);
    assert_eq!(restored.detail, current.detail);
    assert_eq!(
        serde_json::to_vec(
            &reopened
                .workflow_history(replacement, replacement_execution)
                .unwrap()
        )
        .unwrap(),
        serde_json::to_vec(&active_history).unwrap(),
    );
}
