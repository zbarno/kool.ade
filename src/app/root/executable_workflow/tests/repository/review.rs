mod generation;
mod planning_link;
mod remediation_replay;
mod repair_author;
mod route_resume;
use super::*;

pub(super) fn confirm_reviewed_plan(
    app: &mut KooladeApp,
    feature_id: &str,
    assignment: &feature::Assignment,
    plan_digest: &str,
    draft_calls: &AtomicUsize,
    case: Case,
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
    let index = history.iter().position(|event| matches!(&event.transition,
        Transition::PlanReviewObserved {attempt,..} if attempt.receipt == approved.independent_review
            && attempt.snapshot == approved.snapshot && attempt.snapshot_sha256 == approved.sha256
    )).expect("the independent attempt was observed before releasing the review gate");
    let graph = crate::core::executable_workflow::StoredDefinition::load(&assignment.store, key)
        .unwrap()
        .graph;
    let before = crate::core::executable_workflow::ExecutionView::replay(
        &graph,
        execution,
        &history[..index],
    )
    .unwrap();
    let after = crate::core::executable_workflow::ExecutionView::replay(
        &graph,
        execution,
        &history[..=index],
    )
    .unwrap();
    remediation_replay::check_prefixes(&graph, execution, &history, index);
    assert!(before.plan_review_attempts.is_empty());
    assert_eq!(before.nodes, after.nodes);
    assert!(after.reviewed_plans.is_empty());
    assert_eq!(
        after
            .plan_review_attempts
            .values()
            .map(Vec::len)
            .sum::<usize>(),
        1
    );
    let mut repeated = history[..=index].to_vec();
    let mut duplicate = history[index].clone();
    duplicate.sequence += 1;
    repeated.push(duplicate);
    assert!(
        crate::core::executable_workflow::ExecutionView::replay(&graph, execution, &repeated)
            .is_err()
    );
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
    if key.version != std::num::NonZeroU32::MIN {
        let stale = DefinitionKey {
            version: std::num::NonZeroU32::MIN,
            ..key
        };
        assert!(
            app.approve_workflow_plan(stale, execution, "approve_plan", &approved.sha256)
                .is_err_and(|error| error.contains("no longer waiting"))
        );
        let current = crate::core::planning_work::load_one(&assignment.store, key.task_intent)
            .unwrap()
            .planning_workflow
            .unwrap();
        assert!(current.execution != execution);
        assert!(
            app.approve_workflow_plan(key, current.execution, "approve_plan", &approved.sha256)
                .is_err_and(|error| error.contains("no longer waiting"))
        );
        assert_eq!(
            WorkflowJournal::open(&assignment.store, key, execution)
                .unwrap()
                .read()
                .unwrap()
                .len(),
            history.len()
        );
    }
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
    let authored = Arc::new(AtomicUsize::new(0));
    let (implementation, execution) =
        crate::core::planning_work::load_one(&assignment.store, key.task_intent)
            .unwrap()
            .planning_workflow
            .unwrap()
            .phase_run(key.task_intent, SourceFile::Implementation);
    let omit_qa_once = case == Case::Hold;
    let expected_calls = if omit_qa_once { 2 } else { 1 };
    if case == Case::Hold {
        route_resume::check(app, assignment, implementation, execution);
    }
    app.task_harness = Some(if omit_qa_once {
        Box::new(repair_author::OmitQaOnce {
            calls: authored.clone(),
            store: assignment.store.clone(),
            key: implementation,
        })
    } else {
        Box::new(Author(authored.clone()))
    });
    until(app, |s| *s == PlanningStage::ImplementationPlanned);
    let compiled = StoredDefinition::load(&assignment.store, implementation).unwrap();
    assert_eq!(compiled.graph.template(), "feature-implementation-v1");
    compiled
        .graph
        .validate_phase_contract(SourceFile::Implementation)
        .unwrap();
    assert_eq!(authored.load(Ordering::SeqCst), expected_calls);
    let handoff =
        feature::implementation_input(&assignment.store, implementation, execution).unwrap();
    assert_eq!(handoff.reviewed_plan.sha256, approved.sha256);
    assert_eq!(handoff.git_intent, assignment.intent);
    if key.version == std::num::NonZeroU32::MIN {
        planning_link::check(&assignment.store, implementation, execution, &handoff);
    } else {
        assert_eq!(handoff.planning_execution, assignment.execution);
        assert_ne!(handoff.planning_execution, execution);
    }
    // The fixture temporarily changed the persisted binding to exercise stale workers.
    // Refresh its board revision before resuming the live controller.
    let Screen::Connected(project) = &mut app.screen else {
        unreachable!()
    };
    project.planning_work = crate::core::planning_work::load(&assignment.store).unwrap();
    project.state.baseline_planning_revision = assignment.store.revision().unwrap();

    // Simulate an interruption between recording the provider response and
    // publishing the definition. Recovery must reuse the exact recorded source.
    let definition = format!(
        "workflows/definitions/{}/implementation/1/definition.json",
        key.task_intent
    );
    let definition_path = assignment
        .store
        .resolve(std::path::Path::new(&definition))
        .unwrap();
    std::fs::remove_file(definition_path).unwrap();
    author::Assignment {
        store: assignment.store.clone(),
        repo: assignment.repo.clone(),
        key: implementation,
        execution,
        goal: handoff.snapshot.original_goal.clone(),
        template: PlanningTemplate::Feature,
        workspace: crate::execution::contract::WorkspaceRef {
            project_id: assignment.store.project_id.to_string(),
            task_id: key.task_intent.to_string(),
            source_sha: assignment.intent.source_sha.clone(),
        },
    }
    .run(
        Box::new(Author(authored.clone())),
        Arc::new(AtomicBool::new(false)),
    )
    .unwrap();
    assert_eq!(authored.load(Ordering::SeqCst), expected_calls);
    assert_eq!(
        StoredDefinition::load(&assignment.store, implementation)
            .unwrap()
            .graph
            .digest(),
        compiled.graph.digest()
    );
    until(app, |s| *s == PlanningStage::WorkspacePrepared);
    let implementation_journal =
        WorkflowJournal::open(&assignment.store, implementation, execution).unwrap();
    let events = implementation_journal.read().unwrap();
    assert!(matches!(
        events.last().unwrap().transition,
        Transition::WorkspacePrepared { .. }
    ));
    feature::prepare_workspace(
        &assignment.store,
        &assignment.repo,
        implementation,
        execution,
        Arc::new(AtomicBool::new(false)),
    )
    .unwrap();
    assert_eq!(implementation_journal.read().unwrap().len(), events.len());
    let Transition::WorkspacePrepared { node, digest } = &events.last().unwrap().transition else {
        unreachable!()
    };
    assert!(
        feature::read_presentation(&assignment.store, implementation, execution, node, digest)
            .unwrap()
            .contains(&assignment.intent.source_sha)
    );
    let (checkout, branch) = crate::core::implementation::prepare_workflow_clone(
        &assignment.store,
        &assignment.repo,
        execution,
        &assignment.intent,
        Arc::new(AtomicBool::new(false)),
    )
    .unwrap();
    assert!(branch.starts_with("koolade/"));
    assert_ne!(
        checkout.canonicalize().unwrap(),
        assignment.repo.canonicalize().unwrap()
    );
    let workflow = crate::artifacts::task_docs::load_workflow(&assignment.store).unwrap();
    assert!(!crate::core::workflow::task_generation_approved(
        &assignment.store,
        &workflow,
        feature_id
    ));
    until(app, |s| *s == PlanningStage::Decomposing);
    assert!(crate::core::workflow::task_generation_approved(
        &assignment.store,
        &workflow,
        feature_id
    ));
    let started = implementation_journal.read().unwrap();
    assert!(matches!(
        started.last().unwrap().transition,
        Transition::Started { .. }
    ));
    assert_eq!(
        feature::decomposition::start(&assignment.store, implementation, execution).unwrap(),
        (feature_id.to_owned(), false)
    );
    assert_eq!(implementation_journal.read().unwrap().len(), started.len());
    let Screen::Connected(project) = &app.screen else {
        unreachable!()
    };
    let cards = project
        .planning_work
        .iter()
        .filter(|w| {
            w.kind == crate::core::planning_work::WorkKind::TaskGeneration
                && w.feature_id.as_deref() == Some(feature_id)
        })
        .collect::<Vec<_>>();
    assert_eq!(cards.len(), 1);
    let card = cards[0].key.clone();
    app.start_task_generation(&card, feature_id);
    let Screen::Connected(project) = &app.screen else {
        unreachable!()
    };
    let blocked = project
        .planning_work
        .iter()
        .find(|w| w.key == card)
        .unwrap();
    assert_eq!(
        blocked.status,
        crate::core::planning_work::WorkStatus::NeedsAttention
    );
    assert!(
        blocked.detail.contains("published-spec pin"),
        "{}",
        blocked.detail
    );
    let preserved = checkout.join("operator-note.txt");
    std::fs::write(&preserved, "preserve unrelated edits").unwrap();
    assert!(
        feature::prepare_workspace(
            &assignment.store,
            &assignment.repo,
            implementation,
            execution,
            Arc::new(AtomicBool::new(false))
        )
        .is_err()
    );
    assert_eq!(
        std::fs::read_to_string(&preserved).unwrap(),
        "preserve unrelated edits"
    );
    // The fixture owns this sentinel and has verified the controller preserved it.
    std::fs::remove_file(preserved).unwrap();
    generation::verify_batch(
        app,
        feature_id,
        &handoff,
        implementation,
        execution,
        &card,
        case,
    );
    assert_eq!(draft_calls.load(Ordering::SeqCst), 2);
}
