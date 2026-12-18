mod child_completion;
mod dependencies;
mod recovery;
mod runtime_qa;
mod validation_replay;
use super::*;
use crate::app::root::feature_approval::{publication, tests as native};

pub(super) fn verify_batch(
    app: &mut KooladeApp,
    feature_id: &str,
    input: &feature::ImplementationInput,
    key: DefinitionKey,
    execution: Uuid,
    card: &str,
    case: Case,
) {
    let Screen::Connected(project) = &mut app.screen else {
        unreachable!()
    };
    let snapshot = &input.snapshot;
    let markdown = project
        .state
        .active_features
        .iter()
        .find(|(id, _)| id == feature_id)
        .unwrap()
        .1
        .clone();
    assert!(feature::decomposition::observe(&project.state, key, execution).is_err());
    // Model the external documentation merge only in this disposable Git
    // repository. The implementation branch stays pinned to its original SHA.
    assert!(
        std::process::Command::new("git")
            .args(["switch", "main"])
            .current_dir(&project.state.repo_root)
            .status()
            .unwrap()
            .success()
    );
    publication::stage(
        project,
        feature_id,
        &snapshot.feature_uid,
        &snapshot.content_hash,
        &markdown,
    )
    .unwrap();
    publication::simulate_merged_feature(project, &snapshot.feature_uid, &snapshot.content_hash)
        .unwrap();
    super::super::hosted::push_main(&project.state.repo_root).unwrap();
    let mut reply: serde_json::Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/interview-ready.json"
    )))
    .unwrap();
    reply["updated_specification"] = serde_json::Value::Null;
    reply["document_updates"] = serde_json::Value::Null;
    reply["interview"]["feature_name"] = markdown
        .lines()
        .find_map(|line| line.strip_prefix("# "))
        .expect("the reviewed plan has a title")
        .into();
    let (harness, _) = native::harness(vec![reply.to_string()]);
    app.task_harness = Some(harness);
    app.start_task_generation(card, feature_id);
    assert!(native::finish(app));
    let Screen::Connected(project) = &app.screen else {
        unreachable!()
    };
    assert_eq!(
        project
            .state
            .active_feature
            .as_ref()
            .map(|(id, _)| id.as_str()),
        Some(feature_id),
        "the fixture must retain the reviewed plan as its task-generation focus"
    );
    let (harness, generated) = native::harness(vec![if case != Case::Hold {
        native::decomposer_graph_for(app, feature_id)
    } else {
        dependencies::five_children(app)
    }]);
    app.task_harness = Some(harness);
    app.continue_feature_generation(true);
    assert!(native::finish(app));
    assert_eq!(generated.lock().unwrap().len(), 1);
    until(app, |s| *s == PlanningStage::TasksGenerated);
    let Screen::Connected(project) = &app.screen else {
        unreachable!()
    };
    let journal = WorkflowJournal::open(&project.state.planning_store, key, execution).unwrap();
    let events = journal.read().unwrap();
    let Transition::TaskGraphProduced { node, digest } = &events.last().unwrap().transition else {
        panic!("native task graph missing")
    };
    let text =
        feature::read_presentation(&project.state.planning_store, key, execution, node, digest)
            .unwrap();
    assert!(text.contains(&snapshot.content_hash));
    feature::decomposition::observe(&project.state, key, execution).unwrap();
    assert_eq!(events.len(), journal.read().unwrap().len());
    if case == Case::Revise {
        super::super::revision::approve_at_task_batch(app, key, execution, digest);
        return;
    }
    if case == Case::Hold {
        super::planning_link::check_legacy_replacement(app, key, execution, input);
    }
    let Screen::Connected(project) = &app.screen else {
        unreachable!()
    };
    let contract = crate::core::contract_snapshot::freeze(&project.state)
        .unwrap()
        .unwrap();
    assert_eq!(
        contract.repository_bases.get("root"),
        Some(&input.git_intent.source_sha)
    );
    let documents = crate::artifacts::task_docs::load_board(
        &project.state.planning_store,
        &project.state.workflow,
    );
    let ticket = if case != Case::Hold {
        documents
            .iter()
            .find(|d| {
                d.metadata.as_ref().is_some_and(|m| {
                    m.task_intent_uid.as_deref() == Some(&key.task_intent.to_string())
                })
            })
            .expect("generated child document")
    } else {
        dependencies::child(&documents, "A")
    };
    let meta = ticket.metadata.as_ref().unwrap();
    let code = project.state.repo_root.clone();
    let store = project.state.planning_store.clone();
    let child_text = crate::artifacts::task_docs::visible_content(&ticket.text);
    let claim = |text: &str| feature::group::claim(&store, Some(&meta.uid), Some(meta), text);
    assert!(
        claim(&child_text).is_err(),
        "child must wait for task-group activation"
    );
    until(app, |s| *s == PlanningStage::ImplementingTasks);
    assert!(claim("unrelated task").is_err());
    // The recorded expansion remains authoritative if a task document changes
    // which siblings it names after decomposition.
    let mut altered = meta.clone();
    altered.dependency_uids.push(Uuid::new_v4().to_string());
    let error = feature::group::claim(&store, Some(&meta.uid), Some(&altered), &child_text)
        .expect_err("changed prerequisites must not acquire a worker slot");
    assert!(error.to_string().contains("prerequisites differ"));

    if case == Case::Hold {
        dependencies::verify_slots(&store, &documents);
    }
    {
        // Exercise both a new native task claim and the verifier retained by
        // an already claimed worker across durable pause/resume observations.
        let slot = Arc::new(claim(&child_text).unwrap().unwrap());
        let fence = slot.fence(None);
        let generation = fence.generation();
        let journal = WorkflowJournal::open(&store, key, execution).unwrap();
        use crate::ui::Surface;
        let sequence = journal.read().unwrap().last().unwrap().sequence;
        fence.verify(&generation).unwrap();
        app.set_workflow_paused(key, execution, sequence, true)
            .unwrap();
        let reloaded = crate::core::planning_work::load_one(&store, key.task_intent).unwrap();
        assert!(
            !crate::app::root::executable_workflow::control::dispatch_allowed(&store, &reloaded)
                .unwrap()
        );
        assert!(
            app.set_workflow_paused(key, execution, sequence, false)
                .is_err()
        );
        assert!(
            claim(&child_text)
                .unwrap_err()
                .to_string()
                .contains("suspended")
        );
        assert!(fence.verify(&generation).is_err());
        app.set_workflow_paused(key, execution, sequence + 1, false)
            .unwrap();
        assert!(
            crate::app::root::executable_workflow::control::dispatch_allowed(&store, &reloaded)
                .unwrap()
        );
        fence.verify(&generation).unwrap();
    }
    recovery::settle_real_child(
        &store,
        key,
        execution,
        &code,
        meta,
        &child_text,
        case == Case::CancelSettlement,
    );
    if case == Case::CancelSettlement {
        assert!(
            claim(&child_text).is_err(),
            "durable cancellation retains the fence"
        );
        return;
    }
    assert!(claim(&child_text).unwrap().is_some());
    let state = crate::core::implementation::run_generated_child(&store, &code, &ticket.path)
        .expect("execute and independently review the generated child");
    let journal = WorkflowJournal::open(&store, key, execution).unwrap();
    let events = journal.read().unwrap();
    let [.., started, finished] = events.as_slice() else {
        panic!("missing child events")
    };
    let Transition::ChildStarted {
        node,
        task,
        attempt,
    } = &started.transition
    else {
        panic!("child never started")
    };
    let Transition::ChildFinished {
        node: end_node,
        task: end_task,
        attempt: end_attempt,
        verified_head: Some(head),
    } = &finished.transition
    else {
        panic!("child never produced reviewed code")
    };
    assert_eq!((node, task, attempt), (end_node, end_task, end_attempt));
    let history =
        crate::core::executable_workflow::usage::children::load(&store, key, execution).unwrap();
    assert_eq!(history.attempts.len(), 2);
    assert_eq!(history.attempts[0].metrics.total_tokens, None);
    assert_eq!(
        history.attempts[0].metrics.estimated_cost_usd_micros, None,
        "the disconnected attempt has no credited implementation usage"
    );
    let child = &history.attempts[1];
    assert_eq!(
        (&child.group, &child.task, &child.attempt),
        (node, task, attempt)
    );
    assert_eq!(child.metrics.total_tokens, Some(11));
    assert_eq!(child.metrics.estimated_cost_usd_micros, Some(7));
    assert!(child.metrics.active_implementation_millis > 0);
    assert_eq!(state.verified_head.as_ref(), Some(head));
    assert!(state.pr_url.is_none() && !state.auto_merge);
    assert!(!code.join("implemented.txt").exists());
    assert_eq!(
        std::fs::read_to_string(state.task_repository.join("implemented.txt")).unwrap(),
        "implemented\n"
    );
    let markers = if case != Case::Hold {
        for other in &documents {
            if other.path != ticket.path
                && other
                    .metadata
                    .as_ref()
                    .is_some_and(|m| m.task_intent_uid == meta.task_intent_uid)
            {
                crate::core::implementation::run_generated_child(&store, &code, &other.path)
                    .unwrap();
            }
        }
        Default::default()
    } else {
        dependencies::run_dependents(
            &store,
            &code,
            &documents,
            &state.task_repository,
            key,
            execution,
        )
    };
    until(app, |s| *s == PlanningStage::WorkIntegrated);
    let events = journal.read().unwrap();
    let Transition::GroupIntegrated { node, digest, .. } = &events.last().unwrap().transition
    else {
        panic!("no integrated child work")
    };
    let report = feature::read_presentation(&store, key, execution, node, digest).unwrap();
    let commit = report
        .lines()
        .next()
        .unwrap()
        .strip_prefix("Reviewed integration commit ")
        .unwrap();
    let (workflow, _) = crate::core::implementation::prepare_workflow_clone(
        &store,
        &code,
        execution,
        &input.git_intent,
        Arc::new(AtomicBool::new(false)),
    )
    .unwrap();
    for marker in markers {
        assert!(
            std::process::Command::new("git")
                .args(["cat-file", "-e", &format!("{commit}:{marker}")])
                .current_dir(&workflow)
                .status()
                .unwrap()
                .success()
        );
    }
    let output = std::process::Command::new("git")
        .args(["show", &format!("{commit}:implemented.txt")])
        .current_dir(&workflow)
        .output()
        .unwrap();
    assert!(output.status.success());
    assert_eq!(output.stdout, b"implemented\n");
    if case.repairs() {
        super::super::repair_case::assert_chapters(&workflow, commit);
    }
    assert!(!workflow.join("implemented.txt").exists());
    assert!(
        feature::group::integrate(
            &store,
            &code,
            key,
            execution,
            Arc::new(AtomicBool::new(false))
        )
        .unwrap()
    );
    assert_eq!(events.len(), journal.read().unwrap().len());
    assert!(!code.join("implemented.txt").exists());
    // Isolated aggregate validation includes rootless image preparation and a real test command.
    until_with_timeout(app, Duration::from_secs(120), |s| {
        matches!(
            s,
            PlanningStage::WorkValidated
                | PlanningStage::ValidationFailed
                | PlanningStage::ValidationRepairPending
        )
    });
    let checked = journal.read().unwrap();
    let Transition::ValidationChecked {
        node,
        digest,
        passed,
        ..
    } = &checked.last().unwrap().transition
    else {
        panic!("missing validation result")
    };
    let output = feature::read_presentation(&store, key, execution, node, digest).unwrap();
    if case.repairs() {
        assert!(
            !passed,
            "incompatible child changes passed aggregate validation"
        );
        super::super::repair_case::verify_request(
            &store, &code, key, execution, node, digest, &output,
        );
        if case.live_repair() {
            super::super::repair_case::verify_live_repair(
                app, &store, key, execution, node, &workflow, case,
            );
        }
        return;
    }
    validation_replay::verify_unknown_result(&store, key, execution, &checked);
    assert!(*passed, "{output}");
    assert!(output.contains("Validation attempt 1"));
    assert!(output.contains("Passed · cat implemented.txt"));
    assert!(
        feature::validation::run(
            &store,
            &code,
            key,
            execution,
            Arc::new(AtomicBool::new(false))
        )
        .unwrap()
    );
    assert_eq!(checked.len(), journal.read().unwrap().len());
    let result_path = store
        .resolve(std::path::Path::new(&format!(
            "workflows/definitions/{}/implementation/1/results/{execution}/{node}/attempt-1/result.json",
            key.task_intent
        )))
        .unwrap();
    let log = result_path.with_file_name("check-1.log");
    assert!(output.contains(log.to_str().unwrap()));
    let original_log = std::fs::read(&log).unwrap();
    assert_eq!(
        std::str::from_utf8(&original_log).unwrap().trim(),
        "implemented"
    );
    let altered = vec![b'x'; original_log.len()];
    std::fs::write(&log, altered).unwrap();
    assert!(feature::read_presentation(&store, key, execution, node, digest).is_err());
    assert!(
        feature::validation::run(
            &store,
            &code,
            key,
            execution,
            Arc::new(AtomicBool::new(false))
        )
        .is_err()
    );
    std::fs::write(&log, original_log).unwrap();
    let original = std::fs::read(&result_path).unwrap();
    std::fs::write(&result_path, b"{}").unwrap();
    assert!(
        feature::validation::run(
            &store,
            &code,
            key,
            execution,
            Arc::new(AtomicBool::new(false))
        )
        .is_err()
    );
    std::fs::write(&result_path, original).unwrap();
    app.task_harness = Some(crate::core::implementation::workflow_reviewer_fixture());
    until(app, |s| {
        matches!(
            s,
            PlanningStage::WorkReviewed | PlanningStage::ReviewFindings
        )
    });
    let reviewed = journal.read().unwrap();
    let Transition::IntegrationReviewed {
        node: review_node,
        subject,
        digest: review_digest,
        approved,
    } = &reviewed.last().unwrap().transition
    else {
        panic!("aggregate review missing")
    };
    assert_eq!(subject, digest);
    let details =
        feature::read_presentation(&store, key, execution, review_node, review_digest).unwrap();
    assert!(*approved, "{details}");
    assert!(details.contains(commit));
    assert!(
        feature::review::run(
            &store,
            &code,
            key,
            execution,
            Arc::new(AtomicBool::new(false)),
            crate::core::implementation::workflow_reviewer_fixture().as_ref()
        )
        .unwrap()
    );
    assert_eq!(reviewed.len(), journal.read().unwrap().len());
    use crate::core::executable_workflow::usage::{self, ProviderOperation};
    let attempts = usage::load(&store, key, execution).unwrap();
    let reviews: Vec<_> = attempts.iter().filter(|attempt| matches!(
        &attempt.attempt.operation, ProviderOperation::AggregateReview { node } if node == review_node
    )).collect();
    assert_eq!(reviews.len(), 1);
    let calls = reviews[0].evidence.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].call_id, "synthetic-integrated-review");
    assert_eq!(calls[0].total_tokens, Some(17));
    let (assignment, request) = runtime_qa::verify(
        app,
        &store,
        &code,
        key,
        execution,
        commit,
        review_digest,
        input,
        case == Case::PublishBug,
    );
    child_completion::wait(app, &store, &snapshot.feature_uid);
    if case.publishes() {
        child_completion::finish(app, snapshot);
        runtime_qa::reconciliation::verify(app, &assignment, &request);
    }
}
