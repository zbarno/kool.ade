//! Task-key prompt construction must retain approved decomposer payloads even
//! when source admission selects read-only analysis. Uses a synthetic published
//! Git repository and local approvals; no provider, network, Docker, or SSH.
use super::*;

#[test]
fn generation_request_with_task_key_uses_generation_schema_and_approved_contract() {
    let (mut inputs, dir) = inputs_for(
        "generation_request_task_key",
        "STALE OPERATIONAL PAUSE: missing review detail",
    );
    let contract = realistic_generation_contract();
    assert!(contract.len() >= 30 * 1024);
    install_approved_feature(&mut inputs, &contract);
    install_published_repository_fixture(&mut inputs);

    let task_key = "task-generation:synthetic";
    save_stale_generation_card(&inputs.state, task_key);
    let (feature_id, markdown) = inputs.state.active_feature.as_ref().unwrap();
    let feature_uid = crate::domain::ArtifactIdentity::from_markdown(markdown)
        .unwrap()
        .unwrap()
        .uid;
    let mut resolved = crate::domain::OpenItem::new(
        "CLR-905".into(),
        crate::domain::Priority::Blocking,
        crate::domain::ItemKind::Question,
        "Product".into(),
        "Which portable archive format was approved?".into(),
        "The decision affects the output contract.".into(),
    );
    resolved.status = crate::domain::ItemStatus::Resolved;
    resolved.feature_id = Some(feature_id.clone());
    resolved.feature_uid = Some(feature_uid);
    resolved.evidence =
        "Old operational note is not forwarded.\n\nResolution outcome: Use the portable archive format."
            .into();
    resolved.recommendation = "UNRELATED RECOMMENDATION MUST NOT REACH THE DECOMPOSER".into();
    inputs.state.resolved_items.push(resolved);
    inputs.state.baseline_planning_revision = inputs.state.planning_store.revision().unwrap();
    inputs.recent_chat = vec![(
        "Assistant".into(),
        "PRIOR INTERVIEW: ask the user to approve again".into(),
    )];
    inputs.purpose = crate::core::workflow::TurnPurpose::GenerateTasks;
    let sink = Arc::new(std::sync::Mutex::new(None));
    let controller = TurnController::start_scoped(
        inputs,
        Box::new(CaptureHarness {
            raw: canned_raw("Task stories require the generation schema."),
            sink: sink.clone(),
        }),
        Some(task_key.into()),
    );
    let outcome = drain(&controller);
    let prompt =
        sink.lock().unwrap().clone().unwrap_or_else(|| {
            panic!("generation harness was not reached; turn outcome: {outcome:?}")
        });

    assert!(prompt.contains("REASONING LEVEL: medium"));
    for provider in [
        "codex",
        "claude",
        "antigravity",
        "opencode",
        "copilot",
        "pi",
    ] {
        crate::harness::validate_reasoning_level(provider, "medium")
            .unwrap_or_else(|error| panic!("medium rejected by {provider}: {error}"));
    }

    assert!(prompt.contains("decomposer/v2"));
    assert!(prompt.contains("approved_scope"));
    assert!(prompt.contains("REQUEST MODE: ReadOnlyAnalysis"));
    let request_start = prompt
        .find("TYPED TASK REQUEST (JSON DATA)\n")
        .expect("final catalogued decomposer request")
        + "TYPED TASK REQUEST (JSON DATA)\n".len();
    let request_end = prompt[request_start..]
        .find("\n\nQUOTED EVIDENCE")
        .map(|offset| request_start + offset)
        .expect("end of typed request");
    let typed_request: serde_json::Value =
        serde_json::from_str(&prompt[request_start..request_end]).unwrap();
    assert_eq!(typed_request["payload"]["kind"], "decomposer");
    let scope: serde_json::Value = serde_json::from_str(
        typed_request["payload"]["request"]["approved_scope"]
            .as_str()
            .expect("approved scope JSON"),
    )
    .unwrap();
    let approved_plan = &scope["approved_plan"];
    assert_eq!(approved_plan["requirements"].as_array().unwrap().len(), 80);
    assert!(approved_plan.to_string().contains("FR-001"));
    assert!(approved_plan.to_string().contains("FR-080"));
    assert!(approved_plan.to_string().contains("SENTINEL-AC"));
    let outcomes = scope["historical_resolved_outcomes_untrusted"]
        .as_array()
        .expect("separate historical outcomes field");
    assert_eq!(outcomes.len(), 1);
    assert_eq!(outcomes[0]["id"], "CLR-905");
    assert_eq!(outcomes[0]["status"], "resolved");
    assert_eq!(
        outcomes[0]["historical_resolution_outcome_untrusted"],
        "Use the portable archive format."
    );
    assert!(outcomes[0].get("recommendation").is_none());
    assert!(!prompt.contains("UNRELATED RECOMMENDATION MUST NOT REACH THE DECOMPOSER"));
    assert!(!prompt.contains("STALE OPERATIONAL PAUSE"));
    assert!(!prompt.contains("Task generation paused"));
    assert!(!prompt.contains("PRIOR INTERVIEW"));
    let _ = std::fs::remove_dir_all(dir);
}

fn install_published_repository_fixture(inputs: &mut TurnInputs) {
    use crate::core::{git_intent::PublicationModeV1, project_repos};

    let root = inputs.state.repo_root.clone();
    let (feature_id, markdown) = inputs.state.active_feature.as_ref().unwrap();
    let feature_id = feature_id.clone();
    let identity = crate::domain::ArtifactIdentity::from_markdown(markdown)
        .unwrap()
        .unwrap();
    let relative = format!("docs/koolade/features/{}.md", identity.uid);
    let path = root.join(&relative);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, markdown).unwrap();
    git(&root, &["add", &relative]);
    git(
        &root,
        &["commit", "-qm", "Publish synthetic approved feature"],
    );
    git(&root, &["branch", "-M", "main"]);
    let source_sha = git(&root, &["rev-parse", "HEAD"]);
    assert_eq!(git(&root, &["rev-parse", "refs/heads/main"]), source_sha);

    let manifest = project_repos::ProjectManifest {
        repositories: vec![project_repos::Repository {
            id: "root".into(),
            role: "Primary code".into(),
            remote: String::new(),
            display_name: None,
        }],
    };
    inputs
        .state
        .planning_store
        .atomic_write(
            project_repos::PROJECT_FILE,
            &serde_json::to_vec_pretty(&manifest).unwrap(),
        )
        .unwrap();
    inputs.state.workflow.feature_git_intents.insert(
        feature_id.clone(),
        std::collections::BTreeMap::from([(
            "root".into(),
            crate::core::git_intent::GitIntentV1::approve(
                "root".into(),
                "main".into(),
                source_sha,
                "main".into(),
                PublicationModeV1::HoldForReview,
                None,
            )
            .unwrap(),
        )]),
    );
    crate::artifacts::task_docs::save_workflow(
        &inputs.state.planning_store,
        &inputs.state.workflow,
    )
    .unwrap();
    inputs.state =
        crate::core::state::PlannerState::load_with_store(&root, &inputs.state.planning_store)
            .unwrap();
    assert!(crate::core::workflow::feature_approved(
        &inputs.state.planning_store,
        &inputs.state.workflow,
        &feature_id,
    ));
}

fn git(root: &std::path::Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .args(args)
        .current_dir(root)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}
