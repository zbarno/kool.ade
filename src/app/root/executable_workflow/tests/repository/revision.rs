use super::*;
use crate::core::planning_work::load_one;
use crate::ui::Surface;

/// Exercise operator approval and scheduler recovery through the native app.
/// Replay alone cannot check that the recovered board selects the new version,
/// holds dispatch until Resume, and reuses the same durable task batch.
/// Uses disposable Git, a scripted author, and the locked rootless compiler
/// image. Stops before dispatching child tasks or QA (about one minute warm).
#[test]
#[ignore = "requires Linux rootless Docker and KOOLADE_TEST_APPROVE_LOCKED_IMAGES=1"]
fn native_revision_preserves_the_approved_task_batch_across_restart() {
    feature_from_planning_to_publication(Case::Revise);
}

pub(super) fn approve_at_task_batch(
    app: &mut KooladeApp,
    key: DefinitionKey,
    execution: Uuid,
    digest: &str,
) {
    let old = app.workflow_history(key, execution).unwrap();
    app.set_workflow_paused(key, execution, old.last().unwrap().sequence, true)
        .unwrap();
    let author = Arc::new(AtomicUsize::new(0));
    app.task_harness = Some(Box::new(RevisionAuthor(Author(author.clone()))));
    app.request_workflow_revision(
        key,
        execution,
        "Limit implementation to two parallel tasks.",
    )
    .unwrap();
    let limit = Instant::now() + Duration::from_secs(45);
    loop {
        let Screen::Connected(project) = &mut app.screen else {
            unreachable!()
        };
        project.activity.planning_workflow.next_tick = None;
        advance(project, &mut app.task_harness);
        if project.activity.planning_workflow.worker.is_none() {
            break;
        }
        assert!(Instant::now() < limit, "revision author did not finish");
        std::thread::sleep(Duration::from_millis(30));
    }
    assert_eq!(author.load(Ordering::SeqCst), 1);
    let preview = app
        .workflow_revision_preview(key, execution)
        .unwrap()
        .unwrap();
    assert_eq!(preview.version.get(), 2);
    assert_eq!(
        preview.revision_reason.as_deref(),
        Some("Limit implementation to two parallel tasks.")
    );
    let revised_key = DefinitionKey {
        version: preview.version,
        ..key
    };
    let Screen::Connected(project) = &app.screen else {
        unreachable!()
    };
    let store = project.state.planning_store.clone();
    let path = format!("{}/definition.json", revised_key.directory());
    let original = store.read(&path).unwrap();
    let mut modified: serde_json::Value = serde_json::from_slice(&original).unwrap();
    modified["origin"]["reason"] = "Different requested change.".into();
    store
        .atomic_write(&path, &serde_json::to_vec(&modified).unwrap())
        .unwrap();
    assert!(app.workflow_revision_preview(key, execution).is_err());
    assert!(
        app.approve_workflow_revision(key, execution, &preview.subject)
            .is_err()
    );
    store.atomic_write(&path, &original).unwrap();
    let records = app
        .workflow_provider_usage(revised_key, preview.execution)
        .unwrap();
    assert_eq!(records.len(), 1);
    assert!(matches!(
        records[0].attempt.operation,
        crate::core::executable_workflow::usage::ProviderOperation::Revise { attempt: 1 }
    ));
    assert_eq!(records[0].evidence.calls()[0].total_tokens, Some(13));
    assert_eq!(
        preview.task_graph_reuse,
        Some(("decompose".into(), digest.into()))
    );
    assert!(
        preview
            .changes
            .affected_prior_nodes
            .contains("implement_children")
            && !preview.changes.affected_prior_nodes.contains("decompose")
    );
    assert!(
        app.approve_workflow_revision(key, execution, &"0".repeat(64))
            .is_err()
    );
    assert_eq!(
        app.workflow_history(key, execution).unwrap().len(),
        old.len() + 1
    );
    app.approve_workflow_revision(key, execution, &preview.subject)
        .unwrap();
    assert!(matches!(
        app.workflow_history(key, execution)
            .unwrap()
            .last()
            .unwrap()
            .transition,
        Transition::Paused
    ));
}

pub(super) fn verify_after_restart(app: KooladeApp, assignment: &feature::Assignment) {
    let old_key = DefinitionKey {
        phase: SourceFile::Implementation,
        ..assignment.key
    };
    let old_execution = assignment.execution;
    let store = &assignment.store;
    let snapshot = load_one(store, old_key.task_intent).unwrap();
    let pending = snapshot
        .planning_workflow
        .unwrap()
        .pending_implementation_migration
        .unwrap();
    let replacement = DefinitionKey {
        version: pending.version,
        ..old_key
    };
    let old_history = app.workflow_history(old_key, old_execution).unwrap();
    let old_artifact = old_history
        .iter()
        .find_map(|event| match &event.transition {
            Transition::TaskGraphProduced { digest, .. } => Some(digest),
            _ => None,
        })
        .unwrap();
    let original_batch = crate::artifacts::task_docs::load_workflow(store)
        .unwrap()
        .task_batches
        .len();
    assert!(
        app.workflow_history(replacement, pending.execution)
            .unwrap()
            .is_empty()
    );

    let mut app = board_tests::restart_fixture(app);
    let Screen::Connected(project) = &mut app.screen else {
        unreachable!()
    };
    project.planning_work = crate::core::planning_work::load(store).unwrap();
    assert!(scheduling::next(project).is_none());
    let current = load_one(store, old_key.task_intent).unwrap();
    let binding = current.planning_workflow.as_ref().unwrap();
    assert_eq!(binding.planning_run().execution, old_execution);
    assert_eq!(
        binding.phase_run(old_key.task_intent, old_key.phase),
        (replacement, pending.execution)
    );
    assert_eq!(binding.stage, PlanningStage::ImplementationPlanned);
    assert!(!control::dispatch_allowed(store, &current).unwrap());

    let superseded = app.workflow_history(old_key, old_execution).unwrap();
    assert_eq!(
        serde_json::to_vec(&superseded[..old_history.len()]).unwrap(),
        serde_json::to_vec(&old_history).unwrap()
    );
    assert!(matches!(
        superseded.last().unwrap().transition,
        Transition::Superseded { replacement_execution, .. } if replacement_execution == pending.execution
    ));
    assert!(
        app.set_workflow_paused(
            old_key,
            old_execution,
            old_history.last().unwrap().sequence,
            false
        )
        .is_err()
    );
    let new_history = app
        .workflow_history(replacement, pending.execution)
        .unwrap();
    assert!(matches!(
        new_history.as_slice(),
        [first, second] if matches!(first.transition, Transition::Activated)
            && matches!(second.transition, Transition::Paused)
    ));
    app.set_workflow_paused(replacement, pending.execution, 2, false)
        .unwrap();
    until(&mut app, |stage| *stage == PlanningStage::TasksGenerated);
    let new_history = app
        .workflow_history(replacement, pending.execution)
        .unwrap();
    let Transition::TaskGraphProduced { node, digest } = &new_history.last().unwrap().transition
    else {
        panic!("replacement did not observe the native task batch");
    };
    let output =
        feature::read_presentation(store, replacement, pending.execution, node, digest).unwrap();
    assert!(
        output.contains("Reused from workflow version 1"),
        "{output}"
    );
    assert!(output.contains(old_artifact), "{output}");
    assert_eq!(
        crate::artifacts::task_docs::load_workflow(store)
            .unwrap()
            .task_batches
            .len(),
        original_batch
    );
}

struct RevisionAuthor(Author);

impl AiHarness for RevisionAuthor {
    fn label(&self) -> String {
        "fixture revision author".into()
    }

    fn check_available(&self) -> Result<String, crate::error::AppError> {
        Ok(self.label())
    }

    fn execute(&self, request: &PlanningRequest) -> Result<HarnessOutcome, crate::error::AppError> {
        assert_eq!(
            request.telemetry_phase.as_deref(),
            Some("workflow_revision")
        );
        assert!(request.prompt_body.contains("settled event"));
        assert!(
            request
                .prompt_body
                .contains("Limit implementation to two parallel tasks")
        );
        let mut outcome = self.0.execute(request)?;
        let mut payload: serde_json::Value = serde_json::from_str(&outcome.final_text).unwrap();
        let previous = payload["source"].as_str().unwrap();
        assert!(previous.contains("max_parallel=3"));
        payload["source"] = previous.replace("max_parallel=3", "max_parallel=2").into();
        outcome.final_text = payload.to_string();
        Ok(outcome)
    }
}
