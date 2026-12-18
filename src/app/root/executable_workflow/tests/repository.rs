mod drafter;
mod repair_case;
use repair_case::Case;
mod hosted;
mod pause;
mod review;
mod revision;
use super::*;
use crate::core::executable_workflow::{Transition, WorkflowJournal};
use review::confirm_reviewed_plan;
use sha2::{Digest, Sha256};

use drafter::{Drafter, NATIVE_PLAN, verify_planning_usage};

/// Native Feature creation, source generation, real rootless compilation and
/// controller dispatch must agree on the approved branch while HEAD is on a
/// different commit. A scanner unit test cannot establish that binding.
/// Uses temporary Git and application storage, scripted authors and reviews,
/// and real rootless Docker compilation, image smoke and aggregate verification.
/// Set KOOLADE_TEST_APPROVE_LOCKED_IMAGES=1 to prepare the disposable test home.
#[test]
#[ignore = "requires Linux rootless Docker and KOOLADE_TEST_APPROVE_LOCKED_IMAGES=1"]
fn feature_graph_inspects_the_approved_branch_and_persists_its_output() {
    feature_from_planning_to_publication(Case::Hold);
}

/// Verify that native child completion, aggregate QA and a separate operator
/// approval lead to one observable PR. Requires disposable Git, scripted
/// providers, and Linux rootless Docker for the real aggregate QA fixture.
#[test]
#[ignore = "requires Linux rootless Docker and KOOLADE_TEST_APPROVE_LOCKED_IMAGES=1"]
fn feature_graph_publishes_its_approved_pull_request() {
    feature_from_planning_to_publication(Case::Publish);
}

/// Production boundary: native generated assignment, remote recovery claim marker and durable
/// journal. Unit tests cannot prove those authorities agree after replay. Uses disposable Git,
/// application state and locked rootless Docker (about two minutes warm); no live provider/network.
/// The separate assignment keeps this irreversible transition isolated.
#[test]
#[ignore = "requires Linux rootless Docker and KOOLADE_TEST_APPROVE_LOCKED_IMAGES=1"]
fn feature_graph_rejects_settlement_after_durable_cancellation() {
    feature_from_planning_to_publication(Case::CancelSettlement);
}

/// A lost create response must surface an unknown result and eventually recover
/// the same PR after restart. Only a native scheduler using durable task state
/// can demonstrate this boundary. Uses the same local Git, scripted provider
/// and rootless Docker setup as the normal publication run (about two minutes).
#[test]
#[ignore = "requires Linux rootless Docker and KOOLADE_TEST_APPROVE_LOCKED_IMAGES=1"]
fn feature_graph_recovers_a_lost_pull_request_response() {
    feature_from_planning_to_publication(Case::LostResponse);
}

/// Native Bug planning, approved implementation, aggregate QA and a separate
/// publication approval must keep the Bug task and approved Git assignment
/// through one observed pull request. Only the native scheduler and board
/// can prove the routing. Uses scripted providers, a disposable Git server
/// fixture and locked rootless Docker (about two minutes warm).
#[test]
#[ignore = "requires Linux rootless Docker and KOOLADE_TEST_APPROVE_LOCKED_IMAGES=1"]
fn bug_pilot_publishes_after_native_plan_and_publication_approval() {
    feature_from_planning_to_publication(Case::PublishBug);
}

fn feature_from_planning_to_publication(case: Case) {
    let _lock = crate::test_support::lock_process_environment();
    let mut env = crate::test_support::ProcessEnvironmentGuard::new();
    let local_home = match (
        case.live_repair(),
        std::env::var_os("KOOLADE_LIVE_FIXTURE_PARENT"),
    ) {
        (true, Some(parent)) => tempfile::tempdir_in(parent),
        _ => tempfile::tempdir(),
    }
    .unwrap();
    env.set("KOOLADE_HOME", local_home.path());
    let price_revision = drafter::configure_author_price();
    if case == Case::LostResponse {
        env.set("KOOLADE_TEST_WORKFLOW_HOSTED_CHECKS", "1");
        std::fs::write(local_home.path().join("lose-create-response"), b"").unwrap();
    }
    if case.live_repair() {
        env.set(crate::harness::CODEX_HARNESS_ENV, "codex");
    }
    let (pilot, kind, goal) = if case == Case::PublishBug {
        (
            "bug",
            WorkKind::Bug,
            "Improve the project outline by restoring the missing phase headings.",
        )
    } else {
        ("feature", WorkKind::Feature, "Improve the project outline")
    };
    env.set("KOOLADE_EXECUTABLE_WORKFLOW_PILOT", pilot);
    let mut app = board_tests::fixture_with_origin(|code| {
        hosted::install(code, local_home.path(), &mut env).unwrap()
    });
    let calls = Arc::new(AtomicUsize::new(0));
    app.task_harness = Some(Box::new(Author(calls.clone())));
    let Screen::Connected(project) = &mut app.screen else {
        unreachable!()
    };
    project.state.bootstrap_missing().unwrap();
    let fixture_repo = &project.state.repo_root;
    std::fs::create_dir(fixture_repo.join("qa-fixture")).unwrap();
    case.install_checks(fixture_repo);
    std::fs::write(
        fixture_repo.join("qa-fixture/package.json"),
        r#"{"dependencies":{"react":"1"}}"#,
    )
    .unwrap();
    let service = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/runtime_qa/python_headless");
    for file in ["build.py", "src/server.py", "test_app.py"] {
        let dest = fixture_repo.join(file);
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        std::fs::copy(service.join(file), dest).unwrap();
    }
    for args in [
        vec!["switch", "-q", "-c", "work-base", "main"],
        vec![
            "add",
            "AGENTS.md",
            "qa-fixture",
            "build.py",
            "src/server.py",
            "test_app.py",
        ],
        vec!["commit", "-qm", "Define synthetic project check"],
        vec!["switch", "-q", "main"],
    ] {
        assert!(
            std::process::Command::new("git")
                .args(args)
                .current_dir(fixture_repo)
                .status()
                .unwrap()
                .success()
        );
    }
    hosted::push_source(fixture_repo).unwrap();
    create_work_from(&mut app, "work-base", kind, goal);
    if case == Case::Revise {
        let Screen::Connected(project) = &mut app.screen else {
            unreachable!()
        };
        let binding = project
            .planning_work
            .iter_mut()
            .find_map(|work| work.planning_workflow.as_mut())
            .expect("the revision fixture has a planning assignment");
        binding.pending_planning_run = Some(crate::core::executable_workflow::PlanningRun {
            version: 2.try_into().unwrap(),
            execution: Uuid::new_v4(),
        });
        project.save_planning_work().unwrap();
    }
    let Screen::Connected(project) = &app.screen else {
        unreachable!()
    };
    let work = project
        .planning_work
        .iter()
        .find(|w| w.planning_workflow.is_some())
        .unwrap_or_else(|| panic!("workflow creation failed: {:?}", app.toasts.last_message()));
    assert_eq!(work.kind, kind);
    let sha = work.git_intents["root"].source_sha.clone();
    let (key, execution) = work
        .planning_workflow
        .as_ref()
        .unwrap()
        .phase_run(Uuid::parse_str(&work.uid).unwrap(), SourceFile::Planning);
    let store = project.state.planning_store.clone();
    let root = &project.state.repo_root;
    let git = |args: &[&str]| {
        assert!(
            std::process::Command::new("git")
                .current_dir(root)
                .args(args)
                .output()
                .unwrap()
                .status
                .success()
        )
    };
    git(&["switch", "-c", "other"]);
    std::fs::write(
        root.join("package.json"),
        r#"{"name":"unrelated-checkout"}"#,
    )
    .unwrap();
    git(&["add", "package.json"]);
    git(&["commit", "-qm", "Add unrelated manifest"]);
    until(&mut app, |s| *s == PlanningStage::Running);
    let draft_calls = Arc::new(AtomicUsize::new(0));
    let plan = case.plan();
    if case == Case::Hold {
        pause::during_first_draft(&mut app, &store, key, execution, &draft_calls, &plan);
    } else {
        app.task_harness = Some(Box::new(Drafter {
            calls: draft_calls.clone(),
            plan: plan.clone(),
            release: None,
        }));
    }
    until(&mut app, |s| {
        matches!(s, PlanningStage::PlanReviewReady { .. })
    });
    assert_eq!(draft_calls.load(Ordering::SeqCst), 2);
    verify_planning_usage(&store, key, execution, &price_revision);
    let history = WorkflowJournal::open(&store, key, execution)
        .unwrap()
        .read()
        .unwrap();
    let outputs: std::collections::BTreeMap<_, _> = history
        .into_iter()
        .filter_map(|e| match e.transition {
            Transition::ArtifactProduced { node, digest, .. } => Some((node, digest)),
            _ => None,
        })
        .collect();
    assert_eq!(outputs.len(), 3);
    let digest = &outputs["discover_context"];
    let bytes = store
        .read(format!(
            "{}/results/{execution}/discover_context/artifact_ref.json",
            key.directory()
        ))
        .unwrap();
    assert_eq!(format!("{:x}", Sha256::digest(&bytes)), *digest);
    let record: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(record["profile"]["key"]["commit_sha"], sha);
    assert!(
        !record["profile"]["manifests"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["path"] == "package.json")
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let plan_digest = &outputs["generate_plan"];
    assert_eq!(
        feature::read_presentation(&store, key, execution, "generate_plan", plan_digest).unwrap(),
        plan
    );
    assert!(
        feature::read_presentation(&store, key, execution, "generate_spec", plan_digest).is_err()
    );
    assert!(
        feature::read_presentation(
            &store,
            key,
            execution,
            "discover_context",
            &outputs["discover_context"]
        )
        .unwrap()
        .contains(&sha)
    );
    until(&mut app, |stage| {
        matches!(stage, PlanningStage::NativePlanReview { .. })
    });
    let Screen::Connected(project) = &app.screen else {
        unreachable!()
    };
    let work = project
        .planning_work
        .iter()
        .find(|w| w.planning_workflow.is_some())
        .unwrap();
    let feature_id = work.feature_id.as_ref().unwrap();
    let feature_uid = work.feature_uid.as_ref().unwrap();
    let card = project
        .planning_work
        .iter()
        .find(|w| {
            w.kind == WorkKind::PlanConfirmation && w.feature_uid.as_ref() == Some(feature_uid)
        })
        .expect("native confirmation card");
    assert!(!card.plan_confirmation.as_ref().unwrap().ready);
    let definition = crate::core::executable_workflow::StoredDefinition::load(&store, key).unwrap();
    let journal = WorkflowJournal::open(&store, key, execution).unwrap();
    let history = journal.read().unwrap();
    let view = crate::core::executable_workflow::ExecutionView::replay(
        &definition.graph,
        execution,
        &history,
    )
    .unwrap();
    assert_eq!(view.waiting_for.get("review_plan"), Some(plan_digest));
    let mut invalid = history.last().unwrap().clone();
    invalid.sequence += 1;
    invalid.transition = Transition::ApprovalRecorded {
        node: "review_plan".into(),
        subject: plan_digest.clone(),
        receipt: Uuid::new_v4(),
    };
    assert!(journal.append(invalid).is_err());
    let revision = store.revision().unwrap();
    let again = feature::bind_native_plan(
        &store,
        key,
        execution,
        "review_plan",
        plan_digest,
        "Recovered project outline",
        &revision,
    )
    .unwrap();
    assert_eq!(&again.feature_id, feature_id);
    assert_eq!(again.revision, revision);
    assert!(again.markdown.contains(&plan));
    let native_identity = crate::domain::ArtifactIdentity::from_markdown(&again.markdown)
        .unwrap()
        .unwrap();
    let native_snapshot = crate::core::lifecycle::plan_snapshot::from_feature_with_author(
        &store,
        feature_id,
        &native_identity,
        &again.markdown,
        &crate::core::workflow::feature_contract(&again.markdown),
    )
    .unwrap();
    assert_eq!(
        native_snapshot.original_goal_ref,
        format!("task_intent:{}#original_goal", key.task_intent)
    );
    assert_eq!(native_snapshot.original_goal, goal);
    assert!(native_snapshot.author_run_id.is_some());
    assert!(
        crate::artifacts::product_docs::current_document(&store, &format!("feature:{feature_id}"))
            .unwrap()
            .is_some()
    );
    let feature_id = feature_id.to_owned();
    let assignment = feature::Assignment {
        store,
        key,
        execution,
        repo: project.state.repo_root.clone(),
        repositories: project.state.repositories.clone(),
        intent: work.git_intents["root"].clone(),
    };
    let stage = assignment
        .run(&AtomicBool::new(false), |_| panic!("replayed generation"))
        .unwrap();
    assert!(
        matches!(stage,PlanningStage::NativePlanReview{subject,..} if subject==outputs["generate_plan"])
    );
    confirm_reviewed_plan(
        &mut app,
        &feature_id,
        &assignment,
        plan_digest,
        &draft_calls,
        case,
    );
    if case == Case::Revise {
        revision::verify_after_restart(app, &assignment);
        return;
    }
    if case.publishes() {
        until(&mut app, |s| {
            matches!(s, PlanningStage::PullRequestOpened { .. })
        });
        let root =
            crate::core::planning_work::load_one(&assignment.store, key.task_intent).unwrap();
        assert_eq!(root.kind, kind);
        assert_eq!(root.git_intents["root"], assignment.intent);
    }
    let path = format!(
        "{}/results/{execution}/generate_plan/artifact_ref.json",
        key.directory()
    );
    assignment.store.atomic_write(&path, b"altered").unwrap();
    assert!(
        feature::read_presentation(
            &assignment.store,
            key,
            execution,
            "generate_plan",
            plan_digest
        )
        .unwrap_err()
        .to_string()
        .contains("changed")
    );
}
