use super::super::*;
use crate::domain::OpenItem;

#[path = "fixture/store.rs"]
mod store;
pub(crate) use store::{planning_store, private_store_root};

pub(in crate::app::root) fn decomposer_graph(app: &KooladeApp) -> String {
    let Screen::Connected(project) = &app.screen else {
        panic!("project remains connected")
    };
    let (feature_id, _) = project
        .state
        .active_feature
        .as_ref()
        .expect("active feature");
    decomposer_graph_for(app, feature_id)
}

pub(in crate::app::root) fn decomposer_graph_for(app: &KooladeApp, feature_id: &str) -> String {
    use crate::harness::prompt_catalog::{TaskDraftV1, TaskGraphV1};
    let Screen::Connected(project) = &app.screen else {
        panic!("project remains connected")
    };
    let state = &project.state;
    let markdown = &state
        .active_features
        .iter()
        .find(|(id, _)| id == feature_id)
        .expect("active feature for task generation")
        .1;
    let identity = crate::domain::ArtifactIdentity::from_markdown(markdown)
        .unwrap()
        .unwrap();
    let contract = crate::core::workflow::feature_contract(markdown);
    let snapshot = crate::core::lifecycle::plan_snapshot::from_feature_with_author(
        &state.planning_store,
        feature_id,
        &identity,
        markdown,
        &contract,
    )
    .unwrap();
    let goal = crate::core::lifecycle::LifecycleStore::new(&state.planning_store)
        .load_feature(&identity.uid)
        .unwrap();
    let intent = state
        .workflow
        .feature_git_intents
        .get(feature_id)
        .and_then(|intents| intents.get("root"))
        .unwrap();
    let repository = state
        .repositories
        .repositories
        .iter()
        .find(|repository| repository.id == "root")
        .unwrap();
    let checkout = state
        .repositories
        .target(&state.planning_store, &state.repo_root, &repository.id)
        .unwrap();
    let sha = std::process::Command::new("git")
        .args([
            "rev-parse",
            "--verify",
            &format!("refs/heads/{}^{{commit}}", intent.source_ref),
        ])
        .current_dir(checkout)
        .output()
        .unwrap();
    assert!(sha.status.success());
    let sha = String::from_utf8(sha.stdout).unwrap().trim().to_owned();
    let tasks = snapshot
        .requirements
        .iter()
        .enumerate()
        .map(|(index, requirement)| TaskDraftV1 {
            uid: uuid::Uuid::new_v5(
                &uuid::Uuid::parse_str(&identity.uid).unwrap(),
                requirement.stable_id.as_bytes(),
            )
            .hyphenated()
            .to_string(),
            title: format!("Implement requirement {}", index + 1),
            goal: requirement.text.clone(),
            intent: "Implement the approved requirement.".into(),
            non_goals: vec!["Do not expand the approved plan.".into()],
            requirements: vec![requirement.stable_id.clone()],
            acceptance_criteria: vec!["The approved requirement is observable.".into()],
            tests: vec!["Run the focused requirement test.".into()],
            relevant_files: vec![format!("src/approved_requirement_{index}.rs")],
            dependencies: Vec::new(),
            repository_id: repository.id.clone(),
            source_branch: intent.source_ref.clone(),
            source_sha: Some(sha.clone()),
            destination_branch: intent.destination_ref.clone(),
            estimated_concurrency_risks: vec!["The task owns its listed path.".into()],
            subtasks: Vec::new(),
        })
        .collect();
    serde_json::to_string(&TaskGraphV1 {
        feature_uid: identity.uid,
        approved_spec_ref: snapshot.uid,
        decision_refs: goal.decision_refs,
        approved_plan_hash: snapshot.content_hash,
        approved_requirement_ids: snapshot
            .requirements
            .iter()
            .map(|requirement| requirement.stable_id.clone())
            .collect(),
        tasks,
    })
    .unwrap()
}

pub(crate) fn setup() -> (KooladeApp, std::path::PathBuf, serde_json::Value) {
    let mut app = fixture();
    // Timestamp-only names can collide when nextest starts these fixtures in
    // parallel. Each approval flow owns a fully isolated project and record
    // store, so use a random suffix instead of relying on clock resolution.
    let root = std::env::temp_dir().join(format!(
        "koolade-approval-{}",
        uuid::Uuid::new_v4().hyphenated()
    ));
    std::fs::create_dir_all(&root).unwrap();
    for args in [
        vec!["init", "-q", "-b", "main"],
        vec!["config", "user.name", "Fixture"],
        vec!["config", "user.email", "fixture@example.test"],
    ] {
        assert!(
            std::process::Command::new("git")
                .args(args)
                .current_dir(&root)
                .status()
                .unwrap()
                .success()
        );
    }
    crate::core::state::test_support::seed_published_product_document(&root).unwrap();
    let published_root = root.join("docs/koolade");
    let product_dir = published_root.join("product");
    std::fs::create_dir_all(&product_dir).unwrap();
    std::fs::write(
        published_root.join("AGENTS.md"),
        "# Navigation\n\n- [product/](./product/AGENTS.md) - Published product documentation.\n- [features/](./features/AGENTS.md) - Published feature specifications.\n",
    )
    .unwrap();
    std::fs::write(
        product_dir.join("AGENTS.md"),
        "# Navigation\n\n- [overview.md](./overview.md) - Synthetic product overview.\n- [current-capabilities.md](./current-capabilities.md) - Synthetic current capabilities.\n",
    )
    .unwrap();
    let capabilities = product_dir.join("current-capabilities.md");
    std::fs::write(
        &capabilities,
        "# Current Capabilities\n\nSynthetic current capability context for approval tests.\n\nSaved searches are not yet available.\n",
    )
    .unwrap();
    assert!(
        std::process::Command::new("git")
            .args([
                "add",
                "docs/koolade/AGENTS.md",
                "docs/koolade/product/AGENTS.md",
                "docs/koolade/product/current-capabilities.md"
            ])
            .current_dir(&root)
            .status()
            .unwrap()
            .success()
    );
    assert!(
        std::process::Command::new("git")
            .args([
                "commit",
                "-q",
                "-m",
                "Seed published test capability context"
            ])
            .current_dir(&root)
            .status()
            .unwrap()
            .success()
    );
    let mut state = crate::core::state::PlannerState::load(&root).unwrap();
    state.bootstrap_missing().unwrap();
    let published_feature_index = published_root.join("features/AGENTS.md");
    let dir = published_root.join("features/CHG-004-saved-searches");
    std::fs::create_dir_all(&dir).unwrap();
    let mut spec = "# CHG-004: Saved searches\n\n**Status:** Ready\n".to_string();
    for heading in [
        "Intent",
        "Current Behavior",
        "Desired Behavior",
        "Scope",
        "Affected Product Areas",
        "Requirements",
        "Decisions and Assumptions",
        "Acceptance Criteria",
    ] {
        spec.push_str(&format!(
            "\n## {heading}\n\nPersist saved searches and restore them after restarting.\n"
        ));
    }
    spec = spec.replace(
        "## Affected Product Areas\n",
        "## Affected Product Areas\n\n`product:current-capabilities`\n",
    );
    let spec_path = dir.join("specification.md");
    spec = crate::artifacts::product_docs::identity::preserve_feature_identity(
        &spec_path, "CHG-004", &spec,
    )
    .unwrap();
    let identity = crate::domain::ArtifactIdentity::from_markdown(&spec)
        .unwrap()
        .unwrap();
    spec = crate::domain::ChangeMetadata::write_markdown(
        &spec,
        &identity,
        crate::domain::ChangeStatus::Ready,
    )
    .unwrap();
    let identity = crate::domain::ArtifactIdentity::from_markdown(&spec)
        .unwrap()
        .unwrap();
    let published_spec_path = published_root
        .join("features")
        .join(format!("{}.md", identity.uid));
    std::fs::write(&published_spec_path, &spec).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::write(
        &published_feature_index,
        format!(
            "# Navigation\n\n- [CHG-004: Saved searches](./{}.md) - Synthetic approved feature context.\n",
            identity.uid
        ),
    )
    .unwrap();
    assert!(
        std::process::Command::new("git")
            .args(["add", "docs/koolade/features"])
            .current_dir(&root)
            .status()
            .unwrap()
            .success()
    );
    assert!(
        std::process::Command::new("git")
            .args(["commit", "-q", "-m", "Seed synthetic published feature"])
            .current_dir(&root)
            .status()
            .unwrap()
            .success()
    );
    state = crate::core::state::PlannerState::load(&root).unwrap();
    let local_store = state.planning_store.clone();
    let mut review: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../../../tests/fixtures/interview-ready.json"
    ))
    .unwrap();
    review["updated_specification"] = serde_json::Value::Null;
    review["document_updates"] = serde_json::Value::Null;
    review["interview"]["feature_name"] = "CHG-004: Saved searches".into();
    state.workflow.brief = Some(serde_json::from_value(review["interview"].clone()).unwrap());
    state.workflow.reviewed_specification = Some("Previous CHG-003 specification".into());
    crate::artifacts::task_docs::save_workflow(&local_store, &state.workflow).unwrap();
    let mut item = OpenItem::new(
        "CLR-026".into(),
        crate::domain::Priority::Normal,
        crate::domain::ItemKind::Question,
        "General".into(),
        "Branch retention choice".into(),
        "Settled".into(),
    );
    item.feature_id = Some("CHG-004".into());
    item.status = crate::domain::ItemStatus::Resolved;
    let (changes, checks) =
        crate::artifacts::items_io::record_changes(&state.planning_store, &[], &[item]).unwrap();
    state
        .planning_store
        .transaction_with_record_revisions(&changes, &checks)
        .unwrap();
    let feature_identity = crate::domain::ArtifactIdentity::from_markdown(&spec)
        .unwrap()
        .unwrap();
    let contract = crate::core::workflow::feature_contract(&spec);
    let author = crate::core::lifecycle::plan_snapshot::PlanAuthorProvenanceV1 {
        feature_uid: feature_identity.uid,
        approval_contract_sha256: format!("{:x}", sha2::Sha256::digest(contract.as_bytes())),
        author_run_id: "00000000-0000-4000-8000-000000000001".into(),
        author_session_id: "00000000-0000-4000-8000-000000000002".into(),
    };
    crate::core::lifecycle::plan_snapshot::record_author(&state.planning_store, &author).unwrap();
    let Screen::Connected(p) = &mut app.screen else {
        panic!()
    };
    p.state = crate::core::state::PlannerState::load_with_store(&root, &local_store).unwrap();
    readiness::seed_test_readiness(&p.state.planning_store, "CHG-004", &spec);
    p.state = crate::core::state::PlannerState::load_with_store(&root, &local_store).unwrap();
    p.task_documents.clear();
    p.implementation_states.clear();
    p.chat_slug = root.join("runtime").to_string_lossy().into_owned();
    p.task_chats.remember_response(
        &p.chat_slug,
        "CLR-026",
        vec![ChatMessage::new(
            ChatRole::Agent,
            "Click Approve feature for implementation for CHG-004.",
            None,
        )],
    );
    (app, root, review)
}
pub(crate) fn approve_test_git_intent(app: &mut KooladeApp, work_key: &str, feature_id: &str) {
    let Screen::Connected(project) = &app.screen else {
        panic!("fixture remains connected");
    };
    let checkout = project
        .state
        .repositories
        .target(
            &project.state.planning_store,
            &project.state.repo_root,
            "root",
        )
        .unwrap();
    let branch = std::process::Command::new("git")
        .args(["branch", "--show-current"])
        .current_dir(checkout)
        .output()
        .unwrap();
    assert!(branch.status.success());
    let branch = String::from_utf8(branch.stdout).unwrap().trim().to_owned();
    let source = crate::core::git_intent::GitIntentSelectionV1 {
        source_ref: branch.clone(),
        destination_ref: branch,
        publication_mode: crate::core::git_intent::PublicationModeV1::CreatePullRequest,
    };
    app.approve_feature_git_intents(
        work_key,
        feature_id,
        std::collections::BTreeMap::from([("root".into(), source)]),
    )
    .unwrap();
    let Screen::Connected(project) = &app.screen else {
        panic!("fixture remains connected");
    };
    assert!(
        project
            .planning_work
            .iter()
            .find(|work| work.key == work_key)
            .is_some_and(|work| work.git_intents.contains_key("root")),
        "test Git intent must be saved before task generation"
    );
}
