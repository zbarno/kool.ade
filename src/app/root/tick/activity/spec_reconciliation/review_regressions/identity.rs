use super::*;

#[test]
// Production boundary: the real Manager disposition guard resolves a distinct
// planning ID, validates its passing implementation receipt, and permits the
// reconciliation candidate. Synthetic local store and receipt; no provider,
// Docker, or network dependency.
fn review_guard_accepts_distinct_ids_with_a_passing_current_receipt() {
    let (mut app, _, ids, _) = fixture(1);
    let Screen::Connected(project) = &mut app.screen else {
        panic!("connected")
    };
    let store = &project.state.planning_store;
    let lifecycle = LifecycleStore::new(store);
    let mut task = lifecycle.load_task(&ids[0]).unwrap();
    let planning_item_uid = uuid::Uuid::new_v4().to_string();
    assert_ne!(task.task_uid, planning_item_uid);
    task.planning_item_uid = Some(planning_item_uid.clone());
    save_task(store, &mut task);

    let resolved = lifecycle
        .task_for_planning_item(&planning_item_uid)
        .unwrap()
        .expect("planning identity resolves its lifecycle task");
    assert_eq!(resolved.task_uid, ids[0]);

    let wrong_identity =
        crate::app::manager::has_unpromoted_nonblocking_findings(project, &ids[0], &ids[0]);
    assert!(wrong_identity.is_err());

    let implementation = implementation_fixture(project, &task, &planning_item_uid);
    let ticket = implementation.ticket.clone();
    let state_dir = crate::core::implementation::state_dir_for_task(
        &project.state.planning_store.root,
        &ticket,
        Some(&planning_item_uid),
    )
    .unwrap();
    std::fs::create_dir_all(&state_dir).unwrap();
    crate::core::implementation::save(&state_dir, &implementation).unwrap();
    project.implementation_states.insert(ticket, implementation);
    assert_ne!(project.state.repo_root, project.state.planning_store.root);

    let missing_receipt = crate::app::manager::has_unpromoted_nonblocking_findings(
        project,
        &ids[0],
        &planning_item_uid,
    );
    assert!(
        missing_receipt
            .unwrap_err()
            .contains("validated current-head code-review receipt is missing")
    );

    let receipt = passing_receipt(project, &task, &planning_item_uid);
    let wrong_root = crate::core::implementation::state_dir_for_task(
        &project.state.repo_root,
        "synthetic-review-task",
        Some(&planning_item_uid),
    )
    .unwrap();
    assert_ne!(state_dir, wrong_root);
    assert!(!wrong_root.join("code-review-v1.json").exists());
    crate::artifacts::atomic_write_bytes(
        &state_dir.join("code-review-v1.json"),
        &serde_json::to_vec(&receipt).unwrap(),
    )
    .unwrap();
    assert!(
        !crate::app::manager::has_unpromoted_nonblocking_findings(
            project,
            &ids[0],
            &planning_item_uid,
        )
        .unwrap()
    );

    let _ = std::fs::remove_dir_all(state_dir);
}

#[test]
fn done_task_with_valid_reconciliation_evidence_has_no_unpromoted_findings() {
    let (mut app, _, ids, _) = fixture(1);
    let Screen::Connected(project) = &mut app.screen else {
        panic!("connected")
    };
    crate::app::root::spec_reconciliation::test_support::complete(
        project,
        &ids[0],
        crate::harness::prompt_catalog::SpecDeltaV1 { deltas: Vec::new() },
        false,
    );

    let task = LifecycleStore::new(&project.state.planning_store)
        .load_task(&ids[0])
        .unwrap();
    assert_eq!(task.phase, TaskPhase::Done);
    let planning_item_uid = task
        .planning_item_uid
        .as_deref()
        .expect("completed fixture retains its planning identity");
    assert!(
        !crate::app::manager::has_unpromoted_nonblocking_findings(
            project,
            &ids[0],
            planning_item_uid,
        )
        .unwrap()
    );
}

fn save_task(
    store: &crate::artifacts::planning_store::PlanningStore,
    task: &mut crate::core::lifecycle::TaskRecord,
) {
    let path = format!("state/lifecycle_tasks/{}.json", task.task_uid);
    let (mut wrapper, revision) = store.read_record::<serde_json::Value>(&path).unwrap();
    task.revision = revision + 1;
    wrapper["revision"] = task.revision.into();
    wrapper["record"] = serde_json::to_value(task).unwrap();
    store.save_record(&path, &wrapper, revision).unwrap();
}

fn implementation_fixture(
    project: &crate::app::session::Project,
    task: &crate::core::lifecycle::TaskRecord,
    planning_item_uid: &str,
) -> crate::core::implementation::Implementation {
    let ticket = "synthetic-review-task".to_owned();
    crate::core::implementation::Implementation {
        ticket,
        task_uid: Some(planning_item_uid.to_owned()),
        ticket_text: "Synthetic reviewed task".into(),
        approved_specification: None,
        approved_product_context: None,
        completed_dependency_context: None,
        manager_repair_context: None,
        interrupted_correction_context: None,
        branch: "task/synthetic-review".into(),
        source_branch: None,
        destination_branch: None,
        source_ref: None,
        source_commit: None,
        repository_id: None,
        project_id: None,
        workspace_uid: None,
        repository_identity: None,
        push_repository: None,
        repository_cache: None,
        task_repository_allocation_key: None,
        base: "main".into(),
        base_commit: "a".repeat(40),
        task_repository: project.state.repo_root.clone(),
        task_repository_kind: crate::core::implementation::TaskRepositoryKind::Clone,
        task_repository_ready: false,
        task_repositories: Vec::new(),
        task_repository_commits: Default::default(),
        status: crate::core::implementation::ImplementationStatus::Completed,
        detail: "Synthetic passing lifecycle review fixture".into(),
        pr_url: None,
        verified_head: task.reviewed_code_head_sha.clone(),
        auto_merge: false,
        merged_commit: None,
        pr_state: None,
        pr_details: None,
        pr_checked_at: None,
        pr_check_attempted_at: None,
        pr_check_error: None,
        independent_check: None,
        cleanup: Default::default(),
    }
}

fn passing_receipt(
    project: &crate::app::session::Project,
    task: &crate::core::lifecycle::TaskRecord,
    planning_item_uid: &str,
) -> serde_json::Value {
    use crate::harness::prompt_catalog::{
        CoverageStatus, EvidenceConfidentiality, EvidenceItem, EvidenceOrigin, PromptRole,
        ReviewOutcomeV1, ReviewVerdictV1, RoleInputV1, RolePayloadV1,
    };

    let workspace_uid = project.state.planning_store.project_id.to_string();
    let evidence_id = "verified-test-report-0";
    let author_run_id = uuid::Uuid::new_v4().to_string();
    let author_session_id = uuid::Uuid::new_v4().to_string();
    let reviewer_run_id = uuid::Uuid::new_v4().to_string();
    let reviewer_session_id = uuid::Uuid::new_v4().to_string();
    let prompt = crate::harness::prompt_catalog::render(&RoleInputV1 {
        role: PromptRole::CodeReviewer,
        workspace_uid: workspace_uid.clone(),
        feature_uid: task.feature_uid.clone(),
        task_uid: Some(planning_item_uid.to_owned()),
        original_goal: "Complete the synthetic reviewed task".into(),
        approved_spec_ref: Some("synthetic-approved-plan".into()),
        approved_spec_hash: Some(task.approved_plan_sha256.clone()),
        decision_refs: Vec::new(),
        evidence_manifest: vec![EvidenceItem {
            id: evidence_id.into(),
            workspace_uid,
            origin: EvidenceOrigin::Application,
            confidentiality: EvidenceConfidentiality::WorkspacePrivate,
            source: "synthetic verified report".into(),
            content: "All synthetic required checks passed.".into(),
        }],
        execution_policy_ref: "review/read-only/v1".into(),
        output_schema_version: PromptRole::CodeReviewer.output_schema_version().into(),
        payload: RolePayloadV1::Review {
            subject_revision: "synthetic-base...synthetic-head".into(),
            subject_hash: task.reviewed_code_subject_sha256.clone().unwrap(),
            author_run_id: author_run_id.clone(),
            reviewer_run_id: reviewer_run_id.clone(),
            author_session_id: Some(author_session_id.clone()),
            reviewer_session_id: Some(reviewer_session_id.clone()),
            requirements_matrix: task.approved_requirement_ids.clone(),
            explicit_exclusions: Vec::new(),
        },
    })
    .unwrap()
    .manifest;
    let subject_hash = task.reviewed_code_subject_sha256.clone().unwrap();
    let requirements = task.approved_requirement_ids.clone();
    let verdict = ReviewVerdictV1 {
        subject_hash: subject_hash.clone(),
        examined_files: Vec::new(),
        tested_evidence_ids: vec![evidence_id.into()],
        unexamined_areas: Vec::new(),
        pass: true,
        outcome: Some(ReviewOutcomeV1::Pass),
        coverage: requirements
            .iter()
            .map(|requirement| crate::harness::prompt_catalog::CoverageV1 {
                checklist_observation: None,
                requirement: requirement.clone(),
                status: CoverageStatus::Pass,
                evidence: vec![evidence_id.into()],
            })
            .collect(),
        findings: Vec::new(),
        untested: Vec::new(),
    };
    serde_json::json!({
        "schema_version": 1,
        "task_uid": planning_item_uid,
        "feature_uid": task.feature_uid,
        "subject_hash": subject_hash,
        "diff_hash": task.implementation_sha256,
        "base_sha": "a".repeat(40),
        "head_sha": task.reviewed_code_head_sha,
        "author_run_id": author_run_id,
        "author_session_id": author_session_id,
        "reviewer_run_id": reviewer_run_id,
        "reviewer_session_id": reviewer_session_id,
        "prompt": prompt,
        "requirements": requirements,
        "affected_paths": [],
        "evidence_ids": [evidence_id],
        "verdict": verdict,
    })
}
