use super::*;
use crate::core::executable_workflow::{Transition, WorkflowJournal};
use sha2::{Digest, Sha256};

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
                "Implementation and verification plan for the project outline."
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
/// Uses a temporary Git repository, fake author and a local locked Docker image.
#[test]
#[ignore = "requires Linux rootless Docker with the locked Python image"]
fn feature_graph_inspects_the_approved_branch_and_persists_its_output() {
    let _lock = crate::test_support::lock_process_environment();
    let mut env = crate::test_support::ProcessEnvironmentGuard::new();
    env.set("KOOLADE_EXECUTABLE_WORKFLOW_PILOT", "feature");
    let mut app = board_tests::fixture();
    let calls = Arc::new(AtomicUsize::new(0));
    app.task_harness = Some(Box::new(Author(calls.clone())));
    create_feature(&mut app);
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
    let Screen::Connected(project) = &app.screen else {
        unreachable!()
    };
    let work = project
        .planning_work
        .iter()
        .find(|w| w.planning_workflow.is_some())
        .unwrap();
    let plan_digest = &outputs["generate_plan"];
    assert_eq!(
        feature::read_presentation(&store, key, execution, "generate_plan", plan_digest).unwrap(),
        "Implementation and verification plan for the project outline."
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
        matches!(stage,PlanningStage::PlanReviewReady{subject,..} if subject==outputs["generate_plan"])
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
