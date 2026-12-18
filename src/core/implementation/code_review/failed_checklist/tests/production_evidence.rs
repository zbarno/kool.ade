use super::fixtures::{RestoreHome, commit, git, git_bytes};
use sha2::{Digest as _, Sha256};

#[path = "production_evidence_support.rs"]
mod support;
fn production_evidence(followup: support::Followup) {
    let _environment_lock = crate::test_support::lock_process_environment();
    let home = tempfile::tempdir().unwrap();
    let _home_registration = crate::persistence::register_test_home(home.path());
    let _restore_home = RestoreHome(std::env::var_os("KOOLADE_HOME"));
    unsafe { std::env::set_var("KOOLADE_HOME", home.path()) };

    let planning_root = tempfile::tempdir().unwrap();
    let ticket = "planning/tasks/synthetic-batch/001-synthetic-task.md";
    let ticket_text = "# Synthetic task\n\nFeature: F77\n\n## Acceptance criteria\n\n- AC-1: Normalize surrounding whitespace and lowercase ASCII input.\n";
    let approved_spec = "# Approved synthetic specification\n\n## Acceptance criteria\n\n- AC-1: Normalize surrounding whitespace and lowercase ASCII input.\n";
    let planning_uid = "00000000-0000-4000-8000-000000000031";
    let ticket_identity = crate::domain::ArtifactIdentity {
        uid: planning_uid.into(),
        display_id: "F77".into(),
        title: "Synthetic task".into(),
        parent_uid: Some("00000000-0000-4000-8000-000000000030".into()),
    };
    let identity_seed = format!(
        "<!-- koolade-artifact-id:v1 {} -->",
        serde_json::to_string(&ticket_identity).unwrap()
    );
    let planning_store = crate::artifacts::planning_store::PlanningStore::new(
        uuid::Uuid::nil(),
        planning_root.path(),
        crate::artifacts::planning_store::StoreMode::ManagedLocal,
    );
    support::current::save_task_batch(&planning_store);
    let approved_spec_path = "planning/specifications/approved-synthetic-spec.md";
    planning_store
        .atomic_write(approved_spec_path, approved_spec.as_bytes())
        .unwrap();
    let project_id = crate::persistence::project_slug(planning_root.path());
    let allocation = crate::core::implementation::state_paths::key_for_ticket(ticket);
    let task_repo = crate::persistence::project_dir(&project_id)
        .join("task-repositories")
        .join("synthetic-repo")
        .join(&allocation);
    std::fs::create_dir_all(&task_repo).unwrap();
    git(
        &task_repo,
        &[
            "init",
            "--quiet",
            &format!("--initial-branch=koolade/{allocation}"),
        ],
    );
    let source_path = task_repo.join("src/example.rs");
    std::fs::create_dir_all(source_path.parent().unwrap()).unwrap();
    std::fs::write(
        &source_path,
        "pub fn normalize(value: &str) -> String {\n    value.trim().to_ascii_lowercase()\n}\n",
    )
    .unwrap();
    commit(&task_repo, "synthetic base");
    let base_sha = git(&task_repo, &["rev-parse", "HEAD"]);
    git(&task_repo, &["branch", "main", &base_sha]);
    let ticket_markdown = crate::domain::ArtifactIdentity::preserve_markdown_with_parent(
        ticket_text,
        Some(&identity_seed),
        "F77",
        "Synthetic task",
        ticket_identity.parent_uid.as_deref(),
    )
    .unwrap();
    let git_intent = crate::core::git_intent::GitIntentV1::approve(
        "synthetic-repo".into(),
        "main".into(),
        base_sha.clone(),
        "main".into(),
        crate::core::git_intent::PublicationModeV1::HoldForReview,
        None,
    )
    .unwrap();
    let ticket_metadata = crate::artifacts::task_docs::TaskMetadata::new(
        &ticket_identity,
        "synthetic-repo",
        Vec::new(),
    )
    .unwrap()
    .with_task_intent_uid(Some("00000000-0000-4000-8000-000000000035"))
    .unwrap()
    .with_git_intent(Some(&git_intent))
    .unwrap();
    ticket_metadata.validate_for_execution().unwrap();
    let mut ticket_document =
        crate::artifacts::task_docs::embed(&ticket_markdown, &ticket_metadata).unwrap();
    planning_store
        .atomic_write(ticket, ticket_document.as_bytes())
        .unwrap();
    let (stored_ticket_text, stored_uid, stored_metadata) =
        crate::core::implementation::task::read_ticket_and_identity(&planning_store, ticket)
            .unwrap();
    assert_eq!(stored_ticket_text, ticket_text);
    assert_eq!(stored_uid.as_deref(), Some(planning_uid));
    assert_eq!(stored_metadata.as_ref(), Some(&ticket_metadata));

    let approved_spec_bytes = planning_store.read(approved_spec_path).unwrap();
    let approved_plan_sha256 = format!("{:x}", Sha256::digest(&approved_spec_bytes));
    let task_spec_sha256 = format!(
        "{:x}",
        Sha256::digest(
            serde_json::to_vec(&(1_u16, approved_plan_sha256.as_str(), ticket_text)).unwrap()
        )
    );
    let raw_instructions = vec![
        "require-new-rust-tests first item".into(),
        "second item".into(),
    ];
    let prepared = crate::core::lifecycle::test_support::prepare_corrective_adoption(
        &planning_store,
        &task_spec_sha256,
        &approved_plan_sha256,
        planning_uid,
        ticket_metadata.task_intent_uid.as_deref().unwrap(),
        &raw_instructions,
    );
    let task = prepared.running_task;
    let corrective_plan = task.corrective_plan.as_ref().unwrap().clone();
    ticket_document = support::current::reembed_owner_cycle(
        &planning_store,
        ticket,
        ticket_text,
        &ticket_markdown,
        ticket_metadata,
    );

    std::fs::write(&source_path, support::IMPLEMENTED_SOURCE).unwrap();
    commit(&task_repo, "synthetic implementation");
    let head_sha = git(&task_repo, &["rev-parse", "HEAD"]);
    let diff = git_bytes(
        &task_repo,
        &["diff", "--binary", &format!("{base_sha}...{head_sha}")],
    );

    let mut receipt = super::failed_receipt_for_plan(&corrective_plan);
    assert!(uuid::Uuid::parse_str(&receipt.author_run_id).is_ok());
    assert!(uuid::Uuid::parse_str(&receipt.reviewer_run_id).is_ok());
    assert!(uuid::Uuid::parse_str(&receipt.author_session_id).is_ok());
    assert!(uuid::Uuid::parse_str(&receipt.reviewer_session_id).is_ok());
    receipt.task_uid = planning_uid.into();
    receipt.feature_uid = "F77".into();
    receipt.base_sha = base_sha.clone();
    receipt.head_sha = head_sha.clone();
    receipt.diff_hash = super::super::super::digest(&diff);
    let subject_material = serde_json::to_vec(&(
        "synthetic-review-subject:v1",
        head_sha.as_str(),
        &diff,
        receipt.reviewer_run_id.as_str(),
    ))
    .unwrap();
    receipt.subject_hash = format!("{:x}", Sha256::digest(subject_material));
    receipt.verdict.subject_hash = receipt.subject_hash.clone();
    receipt.affected_paths = vec!["src/example.rs".into()];
    receipt.verdict.examined_files = receipt.affected_paths.clone();
    for finding in &mut receipt.verdict.findings {
        finding.location = "src/example.rs:1".into();
        finding.location_detail = Some(crate::harness::prompt_catalog::ReviewLocationV1 {
            file: "src/example.rs".into(),
            line_start: Some(1),
            line_end: Some(1),
        });
    }
    receipt.evidence_ids.extend([
        "checklist-test-bindings-v1".into(),
        "application-verification-results-v1".into(),
        "diff-0".into(),
    ]);
    let command = "cargo test --lib";
    let command_hash = format!("{:x}", Sha256::digest(command.as_bytes()));
    let expected = super::super::validation::expected_items(&corrective_plan).unwrap();
    let mut markers = expected.keys().cloned().collect::<Vec<_>>();
    markers.sort();
    let report = serde_json::json!({
        "status": "complete",
        "blocker_disposition": "none",
        "summary": "synthetic verification complete",
        "acceptance_criteria": super::fixtures::acceptance_criteria(&markers, &command_hash),
        "verification": [command],
        "remaining": []
    })
    .to_string();
    let state_dir =
        crate::core::implementation::state_paths::state_dir(planning_root.path(), ticket).unwrap();
    std::fs::create_dir_all(&state_dir).unwrap();
    std::fs::write(state_dir.join("verified-report.json"), report.as_bytes()).unwrap();
    let verification =
        super::super::super::review::evidence::from_bound_report(planning_uid, &head_sha, &report)
            .unwrap()
            .unwrap();
    receipt.review_evidence_sha256 =
        super::super::super::review::evidence::retry_evidence_hash(Some(&verification)).unwrap();
    for row in &mut receipt.verdict.coverage {
        row.evidence.extend([
            "diff-0".into(),
            "verified-test-report-0".into(),
            "application-verification-results-v1".into(),
        ]);
    }
    for finding in &mut receipt.verdict.findings {
        finding.evidence = vec!["diff-0".into()];
    }
    let report_bytes = std::fs::read(state_dir.join("verified-report.json")).unwrap();
    crate::core::implementation::code_review::review::persist_verified_author_identity(
        &state_dir,
        &head_sha,
        &report_bytes,
        &crate::harness::ReviewExecutionIdentity {
            execution_id: receipt.author_run_id.clone(),
            session_id: receipt.author_session_id.clone(),
            runtime_qa_screenshot_review: None,
        },
    )
    .unwrap();
    std::fs::write(
        state_dir.join("code-review-v1.json"),
        serde_json::to_vec(&receipt).unwrap(),
    )
    .unwrap();

    assert_ne!(receipt.author_session_id, receipt.reviewer_session_id);
    let task = support::record_terminal_review(&planning_store, &task, &receipt, &head_sha);
    assert_eq!(task.review_history.len(), 13);
    let state = serde_json::json!({
        "schemaVersion": 2,
        "ticket": ticket,
        "task_uid": planning_uid,
        "ticket_text": ticket_text,
        "branch": format!("koolade/{allocation}"),
        "base": "main",
        "base_commit": base_sha,
        "task_repository": task_repo.to_string_lossy(),
        "task_repository_kind": "clone",
        "task_repository_ready": true,
        "task_repositories": [task_repo.to_string_lossy()],
        "task_repository_allocation_key": allocation,
        "repository_id": "synthetic-repo",
        "project_id": project_id,
        "status": "blocked",
        "detail": "synthetic verified implementation",
        "pr_url": null,
        "verified_head": head_sha,
        "merged_commit": null,
        "pr_state": null
    });
    std::fs::write(
        state_dir.join("state.json"),
        serde_json::to_vec(&state).unwrap(),
    )
    .unwrap();

    let evidence = match crate::core::implementation::failed_checklist_evidence(
        &planning_store,
        ticket,
        &task,
    ) {
        Ok(evidence) => evidence,
        Err(_) => {
            let diagnostic = super::super::diagnostics::failed_checklist_evidence_diagnostic(
                &planning_store,
                ticket,
                &task,
            )
            .unwrap_err();
            let stage = support::safe_failure_stage(&diagnostic);
            panic!(
                "production evidence verification failed at {}:{}; synthetic verifier stage: {stage}",
                file!(),
                line!(),
            );
        }
    };
    support::assert_evidence(&evidence, &receipt, &corrective_plan);

    match followup {
        support::Followup::Rejections => support::verify_rejections(
            &planning_store,
            planning_root.path(),
            ticket,
            ticket_document.as_bytes(),
            &task,
            &state_dir,
            &source_path,
            &task_repo,
            &receipt,
        ),
        support::Followup::CurrentBlockers => support::current::assert_current_blockers(
            &planning_store,
            &task_repo,
            ticket,
            ticket_text,
            &task,
        ),
    }
}
