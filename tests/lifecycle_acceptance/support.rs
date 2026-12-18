use koolade::{
    core::lifecycle::{
        FeatureGoal, FeaturePhase, GateActor, GateDecision, GateReceipt, TaskPhase, TaskRecord,
    },
    harness::prompt_catalog::{PromptRole, RoleInputV1, RolePayloadV1, render},
};
pub(super) fn id() -> String {
    uuid::Uuid::new_v4().hyphenated().to_string()
}

pub(super) fn new_feature(feature_uid: String) -> FeatureGoal {
    FeatureGoal {
        schema_version: 1,
        feature_uid,
        original_intent: "Add an accessible search dialog".into(),
        draft: "A search dialog with keyboard dismissal".into(),
        scope: vec!["Search dialog".into()],
        non_goals: vec!["Deployment".into()],
        revision: 0,
        phase: FeaturePhase::Exploring,
        approved_plan_sha256: None,
        plan_snapshot_uid: None,
        plan_snapshot_sha256: None,
        unresolved_questions: Vec::new(),
        decision_refs: Vec::new(),
        review_refs: Vec::new(),
        readiness_evidence_refs: Vec::new(),
        task_uids: Vec::new(),
    }
}

pub(super) fn bootstrap_product(store: &mut koolade::artifacts::planning_store::PlanningStore) {
    const MODULES: [(&str, &str); 6] = [
        ("overview", "Overview"),
        ("users-and-outcomes", "Users and Outcomes"),
        ("current-capabilities", "Current Capabilities"),
        (
            "architecture-and-constraints",
            "Architecture and Constraints",
        ),
        ("decisions", "Decisions"),
        ("quality-and-acceptance", "Quality and Acceptance"),
    ];
    let code = store
        .root
        .parent()
        .expect("fixture local store has a temporary root")
        .join("primary-code");
    let product = code.join("docs/koolade/product");
    std::fs::create_dir_all(&product).unwrap();
    assert!(
        std::process::Command::new("git")
            .args(["init", "-q", "-b", "main"])
            .current_dir(&code)
            .status()
            .unwrap()
            .success()
    );
    std::fs::write(
        product.join("index.md"),
        "# Product Specification\n\nSynthetic published acceptance fixture.\n",
    )
    .unwrap();
    for (id, title) in MODULES {
        std::fs::write(
            product.join(format!("{id}.md")),
            format!(
                "# {title}\n\n## Summary\n\nSynthetic acceptance fixture product context.\n\n## Requirements\n\nThe fixture exercises approved lifecycle reconciliation.\n"
            ),
        )
        .unwrap();
    }
    for args in [
        vec!["add", "docs/koolade/product"],
        vec![
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
            "commit",
            "-q",
            "-m",
            "Publish test product",
        ],
    ] {
        assert!(
            std::process::Command::new("git")
                .args(&args)
                .current_dir(&code)
                .status()
                .unwrap()
                .success()
        );
    }
    store.published_repository_root = Some(code.clone());
    let _test_home = crate::test_home::TestHome::new();
    store.published_spec_pin = Some(
        koolade::core::published_specs::PublishedSpecReader::for_primary_repository(&code)
            .unwrap()
            .pin()
            .unwrap(),
    );
}

pub(super) fn reopen_store(
    store: &koolade::artifacts::planning_store::PlanningStore,
) -> koolade::artifacts::planning_store::PlanningStore {
    let mut reopened = koolade::artifacts::planning_store::PlanningStore::new(
        store.project_id,
        store.root.clone(),
        store.mode,
    );
    reopened.published_repository_root = store.published_repository_root.clone();
    reopened.published_spec_pin = store.published_spec_pin.clone();
    reopened
}

pub(super) fn product_hash(store: &koolade::artifacts::planning_store::PlanningStore) -> String {
    use sha2::Digest as _;
    let rendered = koolade::artifacts::product_docs::render_product(store)
        .unwrap()
        .unwrap();
    format!(
        "{:x}",
        sha2::Sha256::digest(serde_json::to_vec(&Some(rendered)).unwrap())
    )
}

/// Deterministic fake role adapter. It produces only a typed review decision;
/// lifecycle guards still validate the role manifest and artifact binding.
pub(super) fn role_receipt(
    role: PromptRole,
    decision: GateDecision,
    subject: &str,
    hash: &str,
) -> GateReceipt {
    let author_run = id();
    let author_session = id();
    role_receipt_for_author(role, decision, subject, hash, &author_run, &author_session)
}

pub(super) fn role_receipt_for_author(
    role: PromptRole,
    decision: GateDecision,
    subject: &str,
    hash: &str,
    author_run: &str,
    author_session: &str,
) -> GateReceipt {
    let reviewer_run = id();
    let reviewer_session = id();
    let manifest = render(&RoleInputV1 {
        role,
        workspace_uid: id(),
        feature_uid: subject.to_owned(),
        task_uid: (role != PromptRole::PlanReviewer).then(|| subject.to_owned()),
        original_goal: "Add an accessible, responsive search dialog".into(),
        approved_spec_ref: None,
        approved_spec_hash: None,
        decision_refs: Vec::new(),
        evidence_manifest: Vec::new(),
        execution_policy_ref: "acceptance-fixture/v1".into(),
        output_schema_version: role.output_schema_version().into(),
        payload: RolePayloadV1::Review {
            subject_revision: "1".into(),
            subject_hash: hash.into(),
            author_run_id: author_run.to_owned(),
            reviewer_run_id: reviewer_run.clone(),
            author_session_id: Some(author_session.to_owned()),
            reviewer_session_id: Some(reviewer_session.clone()),
            requirements_matrix: vec!["Keyboard users can search and dismiss".into()],
            explicit_exclusions: vec!["Deployment".into()],
        },
    })
    .unwrap()
    .manifest;
    GateReceipt {
        receipt_uid: id(),
        subject_uid: subject.into(),
        subject_sha256: hash.into(),
        actor: GateActor::IndependentReviewer,
        decision,
        recorded_at_unix_ms: 1,
        evidence_refs: vec!["fixture:review-output".into()],
        prompt_sha256: Some(manifest.identity_sha256()),
        prompt_manifest: Some(manifest),
        reviewer_run_id: Some(reviewer_run),
        author_run_id: Some(author_run.to_owned()),
        reviewer_session_id: Some(reviewer_session),
        author_session_id: Some(author_session.to_owned()),
    }
}

pub(super) fn task(
    feature_uid: &str,
    task_uid: &str,
    plan_hash: &str,
    parent: Option<String>,
) -> TaskRecord {
    TaskRecord {
        schema_version: 1,
        task_uid: task_uid.into(),
        feature_uid: feature_uid.into(),
        planning_item_uid: None,
        task_spec_sha256: None,
        approved_requirement_ids: Vec::new(),
        parent_task_uid: parent,
        subtask_uids: Vec::new(),
        dependency_task_uids: Vec::new(),
        phase: TaskPhase::Ready,
        revision: 0,
        approved_plan_sha256: plan_hash.into(),
        implementation_sha256: None,
        reviewed_code_head_sha: None,
        reviewed_code_subject_sha256: None,
        code_review: None,
        review_history: Vec::new(),
        repair_attempts: 0,
        consolidated_repair: None,
        corrective_plan: None,
        qa_correction_authorization: None,
        runtime_qa: None,
        qa_execution: None,
        spec_reconciliation: None,
        spec_reconciliation_blocker: None,
        spec_reconciliation_proposal_sha256: None,
        spec_reconciliation_spec_sha256: None,
        spec_reconciliation_proposal_json: None,
        pr_work_item_uid: None,
    }
}
