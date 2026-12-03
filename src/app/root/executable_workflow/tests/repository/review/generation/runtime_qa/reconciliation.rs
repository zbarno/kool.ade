// The native feature ledger, product specification and passed QA must all identify the
// same input before the graph can advance. This extends the real rootless Feature fixture
// with one local scripted SpecReconciler call and private history reads.
use super::*;
pub(super) fn verify(
    app: &mut KooladeApp,
    a: &feature::qa::Assignment,
    request: &crate::runtime_qa::QaRunRequestV1,
) {
    let (harness, prompts) =
        crate::app::root::feature_approval::tests::harness(vec![r#"{"deltas":[]}"#.into()]);
    app.task_harness = Some(harness);
    until(app, |s| *s == PlanningStage::SpecificationReconciled);
    let prompts = prompts.lock().unwrap();
    assert_eq!(prompts.len(), 1);
    assert!(
        prompts[0].contains(&a.head)
            && prompts[0].contains(&request.qa_run_id)
            && prompts[0].contains("current-product-specification")
    );
    let Screen::Connected(project) = &app.screen else {
        unreachable!()
    };
    let store = &project.state.planning_store;
    let lifecycle = crate::core::lifecycle::LifecycleStore::new(store);
    let revision = lifecycle.load_spec_revision(&a.feature).unwrap().unwrap();
    assert_eq!(revision.implementation_head_sha.as_ref(), Some(&a.head));
    assert_eq!(
        revision.reconciliation_status,
        crate::core::lifecycle::SpecReconciliationStatusV1::Synchronized
    );
    let key = DefinitionKey {
        task_intent: a.task,
        phase: SourceFile::Implementation,
        version: std::num::NonZeroU32::MIN,
    };
    let journal = WorkflowJournal::open(store, key, a.execution).unwrap();
    let events = journal.read().unwrap();
    let Transition::SpecificationReconciled {
        node,
        digest,
        sequence,
        synchronized: true,
        ..
    } = &events.last().unwrap().transition
    else {
        panic!("missing native reconciliation result")
    };
    assert_eq!(*sequence, revision.seq);
    assert!(
        feature::read_presentation(store, key, a.execution, node, digest)
            .unwrap()
            .contains(&a.head)
    );
    // A second workflow observation cannot resolve findings against the same native revision.
    let graph = crate::core::executable_workflow::StoredDefinition::load(store, key)
        .unwrap()
        .graph;
    let mut repeated = events.clone();
    let last = repeated.last_mut().unwrap();
    let mut resolution = last.clone();
    if let Transition::SpecificationReconciled { synchronized, .. } = &mut last.transition {
        *synchronized = false;
    }
    resolution.sequence += 1;
    repeated.push(resolution);
    let error =
        crate::core::executable_workflow::ExecutionView::replay(&graph, a.execution, &repeated)
            .unwrap_err();
    assert!(error.contains("newer native revision"));
    let (unused, calls) = crate::app::root::feature_approval::tests::harness(vec![]);
    assert_eq!(
        crate::app::root::spec_reconciliation::workflow::run(
            store,
            &project.state.repo_root,
            key,
            a.execution,
            Arc::new(AtomicBool::new(false)),
            unused.as_ref()
        )
        .unwrap(),
        PlanningStage::SpecificationReconciled
    );
    let assignment = feature::reconciliation::prepare(
        store,
        &project.state.repo_root,
        key,
        a.execution,
        Arc::new(AtomicBool::new(false)),
    )
    .unwrap();
    let path = format!("{}/attempt/response.txt", assignment.directory);
    let response = store.read(&path).unwrap();
    store.atomic_write(&path, b"{ }").unwrap();
    let error = feature::reconciliation::record(store, key, a.execution, &assignment, &revision)
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("persisted reconciliation input, result or specification history changed")
    );
    store.atomic_write(&path, &response).unwrap();
    let original = lifecycle
        .events_for_feature(&a.feature)
        .unwrap()
        .into_iter()
        .find(|e| e.uid == assignment.origin)
        .unwrap();
    let crate::core::lifecycle::LifecycleEventKind::Feature(proposal) = original.event else {
        panic!("missing workflow QA observation")
    };
    let current = lifecycle.load_feature(&a.feature).unwrap();
    let rejected = lifecycle
        .apply_feature_event(
            &a.feature,
            current.revision,
            &Uuid::new_v4().to_string(),
            proposal,
        )
        .unwrap_err();
    assert!(rejected.to_string().contains("verified native evidence"));
    assert!(calls.lock().unwrap().is_empty());
    assert_eq!(journal.read().unwrap().len(), events.len());
    let store = store.clone();
    let repo = project.state.repo_root.clone();
    // main still lacks the fixture setup commit from work-base. A PR against it
    // would ship files outside the reviewed implementation.
    let extra_changes = feature::publication::prepare(
        &store,
        &repo,
        key,
        a.execution,
        Arc::new(AtomicBool::new(false)),
        unused.as_ref(),
    )
    .unwrap_err();
    assert!(
        extra_changes
            .to_string()
            .contains("destination branch changes the reviewed commits"),
        "{extra_changes:#}"
    );
    assert!(calls.lock().unwrap().is_empty());
    // Simulate the prerequisite arriving on the disposable project's destination.
    assert!(
        std::process::Command::new("git")
            .args(["merge", "--no-edit", "work-base"])
            .current_dir(&repo)
            .status()
            .unwrap()
            .success()
    );
    app.task_harness = Some(crate::core::implementation::workflow_reviewer_fixture());
    until(app, |stage| {
        matches!(stage, PlanningStage::AwaitingPublication { .. })
    });
    let journal = WorkflowJournal::open(&store, key, a.execution).unwrap();
    let prepared = journal.read().unwrap();
    let Transition::PublicationPrepared { node, subject, .. } =
        &prepared.last().unwrap().transition
    else {
        panic!("missing publication evidence")
    };
    let preview = feature::read_presentation(&store, key, a.execution, node, subject).unwrap();
    assert!(
        preview.contains(&a.head)
            && preview.contains("main")
            && preview.contains("implemented.txt")
            && preview.contains("Summarize the reviewed synthetic task changes.")
    );
    // The fixture's child has completed code review but its own runtime QA is pending.
    // The separate aggregate report cannot independently close those native task gates.
    let blocked =
        crate::ui::Surface::workflow_publication_readiness(app, key, a.execution, subject)
            .unwrap_err();
    assert!(
        blocked.contains("completion gates") && blocked.contains("AwaitingRuntimeQa"),
        "{blocked}"
    );
    let gate_revision = store.revision().unwrap();
    let refused = crate::ui::Surface::authorize_workflow_publication(
        app,
        key,
        a.execution,
        subject,
        &"0".repeat(64),
    )
    .unwrap_err();
    assert!(refused.contains("completion gates"), "{refused}");
    assert_eq!(store.revision().unwrap(), gate_revision);
    let stage = feature::publication::prepare(
        &store,
        &repo,
        key,
        a.execution,
        Arc::new(AtomicBool::new(false)),
        unused.as_ref(),
    )
    .unwrap();
    assert_eq!(
        stage,
        PlanningStage::AwaitingPublication {
            subject: subject.clone()
        }
    );
    // The provider may have finished before the controller persisted its response.
    // Recovery must keep the existing claim and ask for investigation.
    let response_path = std::path::Path::new(&assignment.directory)
        .parent()
        .unwrap()
        .join(node)
        .join("pr-preparer/response.txt");
    let claim_path = response_path.with_file_name("claim.json");
    let claim = store.read(&claim_path).unwrap();
    store.remove(&claim_path).unwrap();
    let missing_claim = feature::publication::prepare(
        &store,
        &repo,
        key,
        a.execution,
        Arc::new(AtomicBool::new(false)),
        unused.as_ref(),
    )
    .unwrap_err();
    assert!(
        missing_claim
            .to_string()
            .contains("claim is missing for a prior invocation")
    );
    store.atomic_create(&claim_path, &claim).unwrap();
    let saved = store.read(&response_path).unwrap();
    store.remove(&response_path).unwrap();
    let uncertain = feature::publication::prepare(
        &store,
        &repo,
        key,
        a.execution,
        Arc::new(AtomicBool::new(false)),
        unused.as_ref(),
    )
    .unwrap_err();
    assert!(
        uncertain
            .to_string()
            .contains("Cannot recover the previous PR Preparer response")
    );
    store.atomic_create(&response_path, &saved).unwrap();
    assert!(calls.lock().unwrap().is_empty());
    assert_eq!(journal.read().unwrap().len(), prepared.len());
    let definition = crate::core::executable_workflow::StoredDefinition::load(&store, key).unwrap();
    let view = crate::core::executable_workflow::ExecutionView::replay(
        &definition.graph,
        a.execution,
        &prepared,
    )
    .unwrap();
    assert_eq!(
        view.nodes[node],
        crate::core::executable_workflow::NodeStatus::Waiting
    );
    assert!(!view.completed && !view.artifacts[node].contains_key("pull_request_ref"));
    // Replay verifies scoped receipts without issuing, persisting or dispatching a live approval.
    let scope = "1".repeat(64);
    let work_item = definition.graph.publication_work_item(a.execution, node);
    let receipt = crate::core::lifecycle::GateReceipt::approve_pull_request(
        &work_item.to_string(),
        &scope,
        1,
    );
    let mut history = prepared.clone();
    let mut event = history.last().unwrap().clone();
    event.sequence += 1;
    event.transition = Transition::PublicationAuthorized {
        node: node.clone(),
        preview: subject.clone(),
        scope,
        receipt: Box::new(receipt),
    };
    history.push(event);
    let authorized = crate::core::executable_workflow::ExecutionView::replay(
        &definition.graph,
        a.execution,
        &history,
    )
    .unwrap();
    assert_eq!(
        authorized.nodes[node],
        crate::core::executable_workflow::NodeStatus::Waiting
    );
    assert!(!authorized.artifacts[node].contains_key("pull_request_ref"));
    let Transition::PublicationAuthorized { receipt, .. } =
        &mut history.last_mut().unwrap().transition
    else {
        unreachable!()
    };
    receipt.subject_uid = Uuid::new_v4().to_string();
    assert!(
        crate::core::executable_workflow::ExecutionView::replay(
            &definition.graph,
            a.execution,
            &history,
        )
        .is_err()
    );
    assert_eq!(journal.read().unwrap().len(), prepared.len());
}
