use super::*;

/// Production boundary: persisted opportunity, approval, clone, repair, code-review, runtime-QA,
/// spec, and PR-preparation records flow through the app synchronizer into the durable
/// self-improvement run projection. It proves repair evidence is visible, a changed implementation
/// invalidates prior gates, fresh receipts reach PR-ready state, and reopening/replaying the local
/// stores converges without duplicate transitions. Receipt-matching unit tests cannot prove this
/// cross-record projection. Uses synthetic reviewer/QA evidence, temporary local stores and Git;
/// no provider, Docker, SSH, or network. Setup cost is one headless project fixture and local writes.
#[test]
#[cfg(unix)]
fn synchronize_requires_persisted_user_and_independent_plan_approval_before_ready() {
    use sha2::Digest;
    use std::os::unix::fs::PermissionsExt;

    use crate::core::{
        lifecycle::{FeatureEvent, FeatureGoal, LifecycleStore, TaskPhase, TaskRecord},
        opportunity::{OpportunityDecisionKindV1, OpportunityStore},
        self_improvement::{SelfImprovementPhaseV1 as Phase, SelfImprovementStore},
    };

    // Pursue now probes the authenticated GitHub account. Serialize this
    // process-wide PATH override with other environment-sensitive tests and
    // provide a deterministic synthetic identity instead of depending on the
    // runner's GitHub login.
    let mut environment = crate::test_support::ProcessEnvironmentGuard::new();
    let temp = tempfile::tempdir().unwrap();
    let bin = temp.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let gh = bin.join("gh");
    std::fs::write(&gh, "#!/bin/sh\nprintf '987654321\\n'\n").unwrap();
    std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o700)).unwrap();
    let original_path = std::env::var_os("PATH").unwrap_or_default();
    let path = std::iter::once(bin.clone())
        .chain(std::env::split_paths(&original_path))
        .collect::<Vec<_>>();
    environment.set("PATH", std::env::join_paths(path).unwrap());

    let mut app = crate::app::root::board_tests::fixture();
    let local_git_config = temp.path().join("gitconfig");
    let crate::app::root::Screen::Connected(project) = &app.screen else {
        panic!("fixture should be connected")
    };
    std::fs::write(
        &local_git_config,
        format!(
            "[url \"{}\"]\n\tinsteadOf = https://github.com/zbarno/kool.ade\n",
            project.state.repo_root.display()
        ),
    )
    .unwrap();
    environment.set(
        "GIT_CONFIG_GLOBAL",
        local_git_config.to_string_lossy().into_owned(),
    );
    let uid = {
        let crate::app::root::Screen::Connected(project) = &mut app.screen else {
            panic!("fixture should be connected")
        };
        test_product_proposal(project)
    };
    let context = egui::Context::default();
    crate::app::root::board_tests::click_text(&mut app, &context, "Improvement proposals (1)");
    crate::app::root::board_tests::click_text(&mut app, &context, "Improve planning reliability");
    crate::app::root::board_tests::click_text(&mut app, &context, "Pursue");
    let (planning, run_uid, feature_uid, feature_id) = {
        let crate::app::root::Screen::Connected(project) = &mut app.screen else {
            panic!("fixture should remain connected")
        };
        let planning = project.state.planning_store.clone();
        let opportunities = OpportunityStore::new(&planning);
        assert_eq!(
            opportunities
                .decision_for_opportunity(&uid)
                .unwrap()
                .unwrap()
                .decision,
            OpportunityDecisionKindV1::Pursue
        );
        let run_uid = SelfImprovementStore::run_uid_for_decision(
            &opportunities
                .decision_for_opportunity(&uid)
                .unwrap()
                .unwrap()
                .uid,
        )
        .unwrap();
        let runs = SelfImprovementStore::new(&planning);
        let run = runs.load(&run_uid).unwrap();
        assert_eq!(run.phase, Phase::Planning);
        let feature_id = project
            .state
            .active_feature
            .as_ref()
            .map(|(id, _)| id.clone())
            .expect("Pursue creates its draft product feature");
        let source_branch = std::process::Command::new("git")
            .args(["branch", "--show-current"])
            .current_dir(&project.state.repo_root)
            .output()
            .unwrap();
        assert!(source_branch.status.success());
        let source_branch = String::from_utf8(source_branch.stdout)
            .unwrap()
            .trim()
            .to_owned();
        let source_sha = std::process::Command::new("git")
            .args(["rev-parse", &format!("refs/heads/{source_branch}")])
            .current_dir(&project.state.repo_root)
            .output()
            .unwrap();
        assert!(source_sha.status.success());
        let source_sha = String::from_utf8(source_sha.stdout)
            .unwrap()
            .trim()
            .to_owned();
        project.state.workflow.feature_git_intents.insert(
            feature_id.clone(),
            std::collections::BTreeMap::from([(
                "root".into(),
                crate::test_support::approved_git_intent(
                    "root",
                    &source_branch,
                    &source_sha,
                    "main",
                ),
            )]),
        );
        crate::artifacts::task_docs::save_workflow(
            &project.state.planning_store,
            &project.state.workflow,
        )
        .unwrap();
        (planning, run_uid, run.feature_uid, feature_id)
    };
    let runs = SelfImprovementStore::new(&planning);

    let identity = crate::domain::ArtifactIdentity {
        uid: feature_uid.clone(),
        display_id: feature_id.clone(),
        title: "Persisted approval fixture".into(),
        parent_uid: None,
    };
    let markdown = "# Persisted approval fixture\n\n## Intent\n\nExercise persisted self-improvement approval.\n\n## Current Behavior\n\nThe fixture is not yet approved.\n\n## Desired Behavior\n\nThe approved capability remains bound to its stable ID.\n\n## Capability ID\n\nself-improvement-lifecycle\n\n## Scope\n\n- planning approval projection\n\n## Requirements\n\n- Bind the approved capability ID.\n\n## Acceptance Criteria\n\n- AC-001: The capability ID is persisted in the approved snapshot.\n";
    let approval_contract = "self-improvement test approval contract";
    crate::core::lifecycle::plan_snapshot::record_author(
        &planning,
        &crate::core::lifecycle::plan_snapshot::PlanAuthorProvenanceV1 {
            feature_uid: identity.uid.clone(),
            approval_contract_sha256: format!(
                "{:x}",
                sha2::Sha256::digest(approval_contract.as_bytes())
            ),
            author_run_id: uuid::Uuid::new_v4().hyphenated().to_string(),
            author_session_id: uuid::Uuid::new_v4().hyphenated().to_string(),
        },
    )
    .unwrap();
    let snapshot = crate::core::lifecycle::plan_snapshot::from_feature_with_author(
        &planning,
        &feature_id,
        &identity,
        markdown,
        approval_contract,
    )
    .unwrap();
    let (snapshot_path, snapshot_bytes, snapshot_check) =
        crate::core::lifecycle::plan_snapshot::record_change(&planning, &snapshot)
            .unwrap()
            .unwrap();
    planning
        .transaction_with_record_revisions(&[(snapshot_path, snapshot_bytes)], &[snapshot_check])
        .unwrap();
    let snapshot_uid = snapshot.uid.clone();
    let hash = snapshot.content_hash.clone();
    let lifecycle = LifecycleStore::new(&planning);
    lifecycle
        .create_feature(
            &FeatureGoal {
                schema_version: 1,
                feature_uid: feature_uid.clone(),
                original_intent: "Persisted approval fixture".into(),
                draft: "A fully reviewed plan".into(),
                scope: vec!["planning".into()],
                non_goals: vec!["deployment".into()],
                revision: 0,
                phase: crate::core::lifecycle::FeaturePhase::Exploring,
                approved_plan_sha256: None,
                plan_snapshot_uid: Some(snapshot_uid.clone()),
                plan_snapshot_sha256: Some(hash.clone()),
                unresolved_questions: vec![],
                decision_refs: vec![],
                review_refs: vec![],
                readiness_evidence_refs: vec![],
                task_uids: vec![],
            },
            &uuid::Uuid::new_v4().to_string(),
        )
        .unwrap();
    let feature = lifecycle.load_feature(&feature_uid).unwrap();
    let feature = lifecycle
        .apply_feature_event(
            &feature_uid,
            feature.revision,
            &uuid::Uuid::new_v4().to_string(),
            FeatureEvent::QuestionsRaised {
                questions: vec!["Who owns the approval boundary?".into()],
            },
        )
        .unwrap();
    let question_uid = question_flow::answer_product_question(&mut app, &feature_uid);
    let question_store = crate::core::planning::QuestionStore::new(&planning);
    let (answered_question, _) = question_store.load(&question_uid).unwrap();
    assert_eq!(
        answered_question.status,
        crate::core::planning::QuestionStatus::Answered
    );
    assert_eq!(
        answered_question.answer_text.as_deref(),
        Some("The workspace operator owns approval.")
    );

    question_flow::verify_answer_resolution_gate(
        &lifecycle,
        &planning,
        &feature_uid,
        feature.revision,
        &answered_question,
    );
    let feature = lifecycle
        .apply_feature_event(
            &feature_uid,
            feature.revision,
            &uuid::Uuid::new_v4().to_string(),
            FeatureEvent::AnswersResolved,
        )
        .unwrap();
    let feature = lifecycle
        .apply_feature_event(
            &feature_uid,
            feature.revision,
            &uuid::Uuid::new_v4().to_string(),
            FeatureEvent::ReadinessRecorded {
                evidence_refs: vec!["fixture/readiness".into()],
            },
        )
        .unwrap();
    let feature = lifecycle
        .apply_feature_event(
            &feature_uid,
            feature.revision,
            &uuid::Uuid::new_v4().to_string(),
            FeatureEvent::PlanReady {
                plan_sha256: hash.clone(),
            },
        )
        .unwrap();
    let mut forged_user_approval = user_approval(&snapshot_uid, &hash);
    forged_user_approval.author_run_id = Some(uuid::Uuid::new_v4().hyphenated().to_string());
    assert!(
        lifecycle
            .apply_feature_event(
                &feature_uid,
                feature.revision,
                &uuid::Uuid::new_v4().to_string(),
                FeatureEvent::UserPlanDecision(forged_user_approval),
            )
            .is_err(),
        "agent-attributed data cannot be persisted as a user plan approval"
    );
    synchronize_app_run(&mut app, &lifecycle, &runs, &run_uid).unwrap();
    let projected = runs.load(&run_uid).unwrap();
    assert_eq!(projected.phase, Phase::Planning);
    assert!(projected.clone_uid.is_none());
    assert_app_idle(&mut app);

    let mut user = user_approval(&snapshot_uid, &hash);
    user.evidence_refs = vec![
        format!("plan:{snapshot_uid}"),
        format!(
            "product-spec:{}",
            crate::core::lifecycle::product_spec::current_product_hash(&planning).unwrap()
        ),
    ];
    let (path, bytes, check) = crate::core::lifecycle::plan_snapshot::user_confirmation_change(
        &planning, &snapshot, &user,
    )
    .unwrap()
    .unwrap();
    planning
        .transaction_with_record_revisions(&[(path, bytes)], &[check])
        .unwrap();
    let feature = lifecycle
        .apply_feature_event(
            &feature_uid,
            feature.revision,
            &uuid::Uuid::new_v4().to_string(),
            FeatureEvent::UserPlanDecision(user),
        )
        .unwrap();
    synchronize_app_run(&mut app, &lifecycle, &runs, &run_uid).unwrap();
    let projected = runs.load(&run_uid).unwrap();
    assert_eq!(projected.phase, Phase::Planning);
    assert!(projected.clone_uid.is_none());
    assert_app_idle(&mut app);

    let author_run_id = snapshot.author_run_id.as_deref().unwrap();
    let author_session_id = snapshot.author_session_id.as_deref().unwrap();
    let mut forged_review = independent_plan_review(
        &feature_uid,
        &snapshot_uid,
        &hash,
        author_run_id,
        author_session_id,
    );
    forged_review.reviewer_run_id = forged_review.author_run_id.clone();
    forged_review.reviewer_session_id = forged_review.author_session_id.clone();
    assert!(
        lifecycle
            .apply_feature_event(
                &feature_uid,
                feature.revision,
                &uuid::Uuid::new_v4().to_string(),
                FeatureEvent::PlanReview(forged_review),
            )
            .is_err(),
        "a reviewer receipt reusing the plan author's run and session is not independent"
    );
    synchronize_app_run(&mut app, &lifecycle, &runs, &run_uid).unwrap();
    let projected = runs.load(&run_uid).unwrap();
    assert_eq!(projected.phase, Phase::Planning);
    assert!(projected.clone_uid.is_none());
    assert_app_idle(&mut app);

    let review = independent_plan_review(
        &feature_uid,
        &snapshot_uid,
        &hash,
        author_run_id,
        author_session_id,
    );
    let review_uid = review.receipt_uid.clone();
    let (path, bytes, check) =
        crate::core::lifecycle::plan_snapshot::review_change(&planning, &snapshot, &review)
            .unwrap()
            .unwrap();
    planning
        .transaction_with_record_revisions(&[(path, bytes)], &[check])
        .unwrap();
    let feature = lifecycle
        .apply_feature_event(
            &feature_uid,
            feature.revision,
            &uuid::Uuid::new_v4().to_string(),
            FeatureEvent::PlanReview(review),
        )
        .unwrap();
    lifecycle
        .apply_feature_event(
            &feature_uid,
            feature.revision,
            &uuid::Uuid::new_v4().to_string(),
            FeatureEvent::TaskGraphCreated {
                plan_sha256: hash.clone(),
            },
        )
        .unwrap();
    let feature = lifecycle.load_feature(&feature_uid).unwrap();
    let approved_plan_origins = lifecycle
        .events_for_feature(&feature_uid)
        .unwrap()
        .into_iter()
        .filter(|record| record.task_uid.is_none())
        .map(|record| record.uid)
        .collect::<Vec<_>>();
    let product_spec_hash =
        crate::core::lifecycle::product_spec::current_product_hash(&planning).unwrap();
    let current_spec_sequence = lifecycle
        .load_spec_revision(&feature_uid)
        .unwrap()
        .map_or(0, |revision| revision.seq);
    lifecycle
        .append_spec_revision(
            &feature_uid,
            current_spec_sequence,
            crate::core::lifecycle::SpecRevisionDraftV1 {
                no_change_reason: Some(
                    "Approved-plan fixture reconciles its feature lifecycle triggers against the unchanged product specification.".into(),
                ),
                content_hash: product_spec_hash,
                source_revision: feature.revision,
                produced_by_run_id: None,
                origin_events: approved_plan_origins,
                decision_refs: feature.decision_refs.clone(),
                delta_approval_refs: Vec::new(),
                approved_target_hash: feature.approved_plan_sha256.clone(),
                implementation_head_sha: None,
                reconciliation_status:
                    crate::core::lifecycle::SpecReconciliationStatusV1::Synchronized,
                outcome_reason: None,
                deltas: Vec::new(),
            },
        )
        .unwrap();
    let task_uid = uuid::Uuid::new_v4().hyphenated().to_string();
    let task_text = format!(
        "# Execute the approved lifecycle task\n\nFeature: {feature_id}\n\n## Acceptance Criteria\n\n- The local worker output exists.\n"
    );
    let task_spec_sha256 = format!(
        "{:x}",
        sha2::Sha256::digest(
            serde_json::to_vec(&(1_u16, hash.as_str(), task_text.as_str())).unwrap()
        )
    );
    lifecycle
        .create_task(
            &TaskRecord {
                schema_version: 1,
                task_uid: task_uid.clone(),
                feature_uid: feature_uid.clone(),
                planning_item_uid: Some(task_uid.clone()),
                task_spec_sha256: Some(task_spec_sha256),
                parent_task_uid: None,
                subtask_uids: vec![],
                dependency_task_uids: vec![],
                approved_requirement_ids: vec![],
                phase: TaskPhase::Ready,
                revision: 0,
                approved_plan_sha256: hash.clone(),
                implementation_sha256: None,
                reviewed_code_head_sha: None,
                reviewed_code_subject_sha256: None,
                code_review: None,
                review_history: vec![],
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
            },
            &uuid::Uuid::new_v4().to_string(),
        )
        .unwrap();
    let _ = feature;
    let manifest = crate::core::project_repos::ProjectManifest::load(&planning).unwrap();
    assert_eq!(
        manifest
            .repositories
            .iter()
            .find(|repository| repository.id == "root")
            .unwrap()
            .remote,
        "https://github.com/zbarno/kool.ade"
    );
    assert_eq!(
        crate::core::project_repos::stable_uid(
            &planning.project_id.hyphenated().to_string(),
            "repository",
            "root",
        ),
        runs.load(&run_uid).unwrap().target_repository_uid
    );
    let repo_root = match &app.screen {
        crate::app::root::Screen::Connected(project) => project.state.repo_root.clone(),
        _ => panic!("fixture should remain connected"),
    };
    let mut reopened = crate::app::session::test_support::project_from(&repo_root);
    reopened.state =
        crate::core::state::PlannerState::load_with_store(&repo_root, &planning).unwrap();
    app.screen = crate::app::root::Screen::Connected(Box::new(reopened));

    let crate::app::root::Screen::Connected(project) = &mut app.screen else {
        panic!("reopened fixture should remain connected")
    };
    assert!(project.active_turn.is_none());
    let reopened_opportunities = OpportunityStore::new(&project.state.planning_store);
    assert!(
        reopened_opportunities
            .list()
            .unwrap()
            .iter()
            .any(|proposal| proposal.opportunity_uid == uid)
    );
    let reopened_proposal = reopened_opportunities.load(&uid).unwrap().0;
    assert_eq!(
        reopened_proposal.target.kind,
        crate::core::opportunity::OpportunityTargetKindV1::KooladeProduct
    );
    assert!(
        reopened_proposal
            .related_feature_uids
            .contains(&feature_uid)
    );
    let reopened_decision = reopened_opportunities
        .decision_for_opportunity(&uid)
        .unwrap()
        .unwrap();
    assert_eq!(
        reopened_decision.decision,
        OpportunityDecisionKindV1::Pursue
    );
    assert!(
        project
            .state
            .planning_store
            .list_record_paths("state/lifecycle_features")
            .unwrap()
            .contains(&format!("state/lifecycle_features/{feature_uid}.json"))
    );
    let reopened_feature = LifecycleStore::new(&project.state.planning_store)
        .load_feature(&feature_uid)
        .unwrap();
    assert_eq!(
        reopened_feature.approved_plan_sha256.as_deref(),
        Some(hash.as_str())
    );
    let reopened_run = SelfImprovementStore::new(&project.state.planning_store)
        .load(&run_uid)
        .unwrap();
    assert_eq!(reopened_run.feature_uid, feature_uid);
    assert_eq!(reopened_run.approved_decision_uid, reopened_decision.uid);
    assert_eq!(
        SelfImprovementStore::run_uid_for_decision(&reopened_decision.uid).unwrap(),
        run_uid
    );
    assert!(
        reopened_proposal
            .related_feature_uids
            .contains(&reopened_run.feature_uid)
    );
    app.advance_activity();
    let crate::app::root::Screen::Connected(project) = &mut app.screen else {
        panic!("activity tick should keep the reopened fixture connected")
    };
    let reopened_runs = SelfImprovementStore::new(&project.state.planning_store);
    let projected = reopened_runs.load(&run_uid).unwrap();
    assert_eq!(
        projected.phase,
        Phase::Ready,
        "startup activity did not reconcile the run: {:?}",
        project.activity.pending
    );
    assert_eq!(projected.plan_approval_hash.as_deref(), Some(hash.as_str()));
    assert_eq!(
        projected.capability_id.as_deref(),
        Some("self-improvement-lifecycle")
    );
    assert_eq!(
        projected.independent_plan_review_uid.as_deref(),
        Some(review_uid.as_str())
    );
    assert_eq!(projected.task_uids, vec![task_uid.clone()]);
    assert!(projected.clone_uid.is_none());
    assert_app_idle(&mut app);

    clone_dispatch::verify_clone_dispatch(
        &mut app,
        &lifecycle,
        &runs,
        &run_uid,
        &task_uid,
        &feature_id,
    );
    review_qa::verify_reviewer_and_qa_projection(&mut app, &lifecycle, &runs, &run_uid, &task_uid);
}

#[path = "persisted_projection/clone_dispatch.rs"]
mod clone_dispatch;
#[path = "persisted_projection/fixtures.rs"]
mod fixtures;
#[path = "persisted_projection/question_flow.rs"]
mod question_flow;
#[path = "persisted_projection/review_qa.rs"]
mod review_qa;
use fixtures::*;
