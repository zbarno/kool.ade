mod review;
use super::*;
use crate::core::executable_workflow::{Transition, WorkflowJournal};
use review::confirm_reviewed_plan;
use sha2::{Digest, Sha256};

const NATIVE_PLAN: &str = "## Intent\nImprove the project outline.\n\n## Current Behavior\nThe outline is hard to scan.\n\n## Desired Behavior\nReaders can find each project phase.\n\n## Scope\n- Update outline headings.\n\n## Affected Product Areas\nProject outline in `product:overview`\n\n## Requirements\n- Identify each project phase.\n\n## Decisions and Assumptions\nAdd phase headings and verify navigation with the existing outline test.\n\n## Acceptance Criteria\n- The outline lists the project phases in order.";

struct Drafter(Arc<AtomicUsize>);
impl AiHarness for Drafter {
    fn label(&self) -> String {
        "fixture planning author".into()
    }
    fn check_available(&self) -> Result<String, crate::error::AppError> {
        Ok(self.label())
    }
    fn execute(&self, request: &PlanningRequest) -> Result<HarnessOutcome, crate::error::AppError> {
        assert_eq!(
            request.prompt_manifest.as_ref().unwrap().role_version,
            "workflow_draft/v1"
        );
        let markdown = match self.0.fetch_add(1, Ordering::SeqCst) {
            0 => {
                assert!(request.prompt_body.contains("specification.generate"));
                assert!(request.prompt_body.contains("source_sha"));
                "Feature specification for a clearer project outline."
            }
            1 => {
                assert!(request.prompt_body.contains("planning.generate"));
                assert!(
                    request
                        .prompt_body
                        .contains("Feature specification for a clearer project outline.")
                );
                NATIVE_PLAN
            }
            _ => panic!("unexpected generation"),
        };
        Ok(HarnessOutcome {
            final_text: serde_json::json!({"schema_version":1,"markdown":markdown}).to_string(),
            envelope: None,
            stderr_tail: String::new(),
        })
    }
}

/// Native Feature creation, source generation, real rootless compilation and
/// controller dispatch must agree on the approved branch while HEAD is on a
/// different commit. A scanner unit test cannot establish that binding.
/// Uses temporary Git and application storage, scripted authors and reviews,
/// and real rootless Docker compilation, image smoke and aggregate verification.
/// Set KOOLADE_TEST_APPROVE_LOCKED_IMAGES=1 to prepare the disposable test home.
#[test]
#[ignore = "requires Linux rootless Docker and KOOLADE_TEST_APPROVE_LOCKED_IMAGES=1"]
fn feature_graph_inspects_the_approved_branch_and_persists_its_output() {
    let _lock = crate::test_support::lock_process_environment();
    let mut env = crate::test_support::ProcessEnvironmentGuard::new();
    let local_home = tempfile::tempdir().unwrap();
    env.set("KOOLADE_HOME", local_home.path());
    env.set("KOOLADE_EXECUTABLE_WORKFLOW_PILOT", "feature");
    let mut app = board_tests::fixture();
    let calls = Arc::new(AtomicUsize::new(0));
    app.task_harness = Some(Box::new(Author(calls.clone())));
    let Screen::Connected(project) = &mut app.screen else {
        unreachable!()
    };
    project.state.bootstrap_missing().unwrap();
    let fixture_repo = &project.state.repo_root;
    std::fs::write(
        fixture_repo.join("AGENTS.md"),
        "## Quality gates\n\n- Run `test -f implemented.txt`.\n",
    )
    .unwrap();
    std::fs::create_dir(fixture_repo.join("qa-fixture")).unwrap();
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
            "qa-fixture/package.json",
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
    create_feature_from(&mut app, "work-base");
    let Screen::Connected(project) = &app.screen else {
        unreachable!()
    };
    let work = project
        .planning_work
        .iter()
        .find(|w| w.planning_workflow.is_some())
        .unwrap();
    let sha = work.git_intents["root"].source_sha.clone();
    let key = DefinitionKey {
        task_intent: Uuid::parse_str(&work.uid).unwrap(),
        phase: SourceFile::Planning,
        version: std::num::NonZeroU32::MIN,
    };
    let execution = work.planning_workflow.as_ref().unwrap().execution;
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
    app.task_harness = Some(Box::new(Drafter(draft_calls.clone())));
    until(&mut app, |s| {
        matches!(s, PlanningStage::PlanReviewReady { .. })
    });
    assert_eq!(draft_calls.load(Ordering::SeqCst), 2);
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
    let bytes=store.read(format!("workflows/definitions/{}/planning/1/results/{execution}/discover_context/artifact_ref.json",key.task_intent)).unwrap();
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
        NATIVE_PLAN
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
    assert!(again.markdown.contains(NATIVE_PLAN));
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
    assert_eq!(native_snapshot.original_goal, "Improve the project outline");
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
    );
    let path = format!(
        "workflows/definitions/{}/planning/1/results/{execution}/generate_plan/artifact_ref.json",
        key.task_intent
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
