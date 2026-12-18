use super::*;
#[path = "recovered_implementation/batch.rs"]
mod batch;

#[test]
fn repairing_review_snapshot_with_distinct_task_uids_offers_guidance_and_fences_stale_revision() {
    let mut app = fixture();
    let key = "planning/tasks/fixture/001-task.md";
    let task_uid = uuid::Uuid::new_v4().hyphenated().to_string();
    if let Screen::Connected(project) = &mut app.screen {
        project.queue.auto_build = false;
        project
            .queue
            .save(&project.state.planning_store.root)
            .unwrap();
        let planning_item_uid = batch::persist_fixture_batch(project, key);
        let feature_uid = uuid::Uuid::new_v4().hyphenated().to_string();
        let author_run = uuid::Uuid::new_v4().hyphenated().to_string();
        let reviewer_run = uuid::Uuid::new_v4().hyphenated().to_string();
        let author_session = uuid::Uuid::new_v4().hyphenated().to_string();
        let reviewer_session = uuid::Uuid::new_v4().hyphenated().to_string();
        let prompt_manifest =
            crate::harness::prompt_catalog::render(&crate::harness::prompt_catalog::RoleInputV1 {
                role: crate::harness::prompt_catalog::PromptRole::CodeReviewer,
                workspace_uid: "fixture-workspace".into(),
                feature_uid: feature_uid.clone(),
                task_uid: Some(task_uid.clone()),
                original_goal: "Review the interrupted implementation".into(),
                approved_spec_ref: None,
                approved_spec_hash: None,
                decision_refs: vec![],
                evidence_manifest: vec![],
                execution_policy_ref: "review/fixture/v1".into(),
                output_schema_version: crate::harness::prompt_catalog::PromptRole::CodeReviewer
                    .output_schema_version()
                    .into(),
                payload: crate::harness::prompt_catalog::RolePayloadV1::Review {
                    subject_revision: "fixture-revision".into(),
                    subject_hash: "c".repeat(64),
                    author_run_id: author_run.clone(),
                    reviewer_run_id: reviewer_run.clone(),
                    author_session_id: Some(author_session.clone()),
                    reviewer_session_id: Some(reviewer_session.clone()),
                    requirements_matrix: vec![],
                    explicit_exclusions: vec![],
                },
            })
            .unwrap()
            .manifest;
        let lifecycle = crate::core::lifecycle::LifecycleStore::new(&project.state.planning_store);
        lifecycle
            .create_feature(
                &crate::core::lifecycle::FeatureGoal {
                    schema_version: 1,
                    feature_uid: feature_uid.clone(),
                    original_intent: "Synthetic repair fixture".into(),
                    draft: "Synthetic repair fixture".into(),
                    scope: vec![],
                    non_goals: vec![],
                    revision: 0,
                    phase: crate::core::lifecycle::FeaturePhase::Exploring,
                    approved_plan_sha256: None,
                    plan_snapshot_uid: None,
                    plan_snapshot_sha256: None,
                    unresolved_questions: vec![],
                    decision_refs: vec![],
                    review_refs: vec![],
                    readiness_evidence_refs: vec![],
                    task_uids: vec![],
                },
                &uuid::Uuid::new_v4().hyphenated().to_string(),
            )
            .unwrap();
        let review = crate::core::lifecycle::GateReceipt {
            receipt_uid: uuid::Uuid::new_v4().hyphenated().to_string(),
            subject_uid: task_uid.clone(),
            subject_sha256: "c".repeat(64),
            actor: crate::core::lifecycle::GateActor::IndependentReviewer,
            decision: crate::core::lifecycle::GateDecision::ChangesRequested,
            recorded_at_unix_ms: 1,
            evidence_refs: vec!["fixture/review.json".into()],
            prompt_sha256: Some(prompt_manifest.identity_sha256()),
            prompt_manifest: Some(prompt_manifest),
            reviewer_run_id: Some(reviewer_run),
            author_run_id: Some(author_run),
            reviewer_session_id: Some(reviewer_session),
            author_session_id: Some(author_session),
        };
        let lifecycle_task = crate::core::lifecycle::TaskRecord {
            schema_version: 1,
            task_uid: task_uid.clone(),
            feature_uid,
            planning_item_uid: Some(planning_item_uid.clone()),
            task_spec_sha256: Some("a".repeat(64)),
            parent_task_uid: None,
            subtask_uids: vec![],
            dependency_task_uids: vec![],
            approved_requirement_ids: vec![],
            phase: crate::core::lifecycle::TaskPhase::Repairing,
            revision: 1,
            approved_plan_sha256: "b".repeat(64),
            implementation_sha256: Some("c".repeat(64)),
            reviewed_code_head_sha: None,
            reviewed_code_subject_sha256: None,
            code_review: Some(review.clone()),
            review_history: vec![review],
            repair_attempts: 1,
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
        };
        let lifecycle_path = format!("state/lifecycle_tasks/{task_uid}.json");
        project
            .state
            .planning_store
            .save_record(
                &lifecycle_path,
                &serde_json::json!({
                    "uid": task_uid.clone(),
                    "schemaVersion": 1,
                    "createdAtMs": 1,
                    "updatedAtMs": 1,
                    "revision": 1,
                    "record": lifecycle_task,
                }),
                0,
            )
            .unwrap();
        let mut record = project
            .implementation_states
            .values()
            .next()
            .unwrap()
            .clone();
        record.ticket = key.into();
        record.ticket_text = "# First task".into();
        record.task_uid = Some(planning_item_uid.clone());
        record.status = crate::core::implementation::ImplementationStatus::Implementing;
        record.detail = "Worker stopped after the implementation checkpoint.".into();
        record.pr_url = None;
        record.pr_state = None;
        let state_dir = crate::core::implementation::state_dir_for_task(
            &project.state.planning_store.root,
            key,
            Some(&planning_item_uid),
        )
        .unwrap();
        std::fs::create_dir_all(&state_dir).unwrap();
        crate::artifacts::atomic_write_bytes(
            &state_dir.join("state.json"),
            &crate::core::implementation::serialize_state(&record).unwrap(),
        )
        .unwrap();
        project.implementation_states.insert(key.into(), record);
        project.queue.blocked.remove(key);
        project
            .queue
            .bind_task_documents(&project.task_documents)
            .unwrap();
        project.queue.in_flight.insert(key.into());
        project
            .queue
            .save(&project.state.planning_store.root)
            .unwrap();
        project.queue =
            crate::core::implementation_queue::Queue::load(&project.state.planning_store.root)
                .unwrap();
        project
            .queue
            .bind_task_documents(&project.task_documents)
            .unwrap();
        assert!(project.queue.in_flight.contains(key));
    }

    let ctx = egui::Context::default();
    frame(&mut app, &ctx, vec![]);
    let output = click_text(&mut app, &ctx, "First task");
    assert!(text_position(&output, "Add guidance before resuming").is_some());
    assert!(text_position(&output, "Resume implementation").is_some());
    let output = click_text(&mut app, &ctx, "Add guidance before resuming");
    assert!(text_position(&output, "Submit guidance & resume").is_some());
    ctx.data_mut(|data| {
        data.insert_temp(
            egui::Id::new(("task_answer", key, true)),
            "My answer: preserve the implementation and correct the validation step.".to_owned(),
        )
    });
    frame(&mut app, &ctx, vec![]);
    let binding = ctx
        .data_mut(|data| {
            data.get_temp::<crate::ui::task_detail::InterruptedGuidanceBinding>(egui::Id::new((
                "interrupted_guidance_binding",
                key,
            )))
        })
        .expect("draft is bound to persisted task and implementation revisions");
    let view = crate::ui::Surface::task_detail_view(&mut app, key).unwrap();
    let lifecycle = view.lifecycle.expect("current repair lifecycle view");
    assert_eq!(
        lifecycle.task_phase,
        crate::core::lifecycle::TaskPhase::Repairing
    );
    assert_eq!(lifecycle.task_uid, binding.task_uid);
    assert_eq!(
        view.implementation.as_ref().unwrap().task_uid.as_deref(),
        Some(binding.planning_item_uid.as_str())
    );
    let Screen::Connected(project) = &app.screen else {
        unreachable!()
    };
    crate::app::root::implementation_decision::validate_interrupted_guidance(
        project, key, &binding,
    )
    .expect("persisted interrupted implementation fixture should remain eligible");
    let Screen::Connected(project) = &mut app.screen else {
        unreachable!()
    };
    project.active_implementations.insert(
        key.into(),
        crate::core::implementation::Controller::idle_fixture(),
    );
    assert!(
        crate::app::root::implementation_decision::validate_interrupted_guidance(
            project, key, &binding
        )
        .is_err()
    );
    project.active_implementations.remove(key);

    if let Screen::Connected(project) = &mut app.screen {
        let task_path = format!("state/lifecycle_tasks/{task_uid}.json");
        let (mut wrapper, revision) = project
            .state
            .planning_store
            .read_record::<serde_json::Value>(&task_path)
            .unwrap();
        wrapper["revision"] = (revision + 1).into();
        wrapper["record"]["revision"] = (revision + 1).into();
        project
            .state
            .planning_store
            .save_record(&task_path, &wrapper, revision)
            .unwrap();
    }
    app.dispatch_ui_command(crate::ui::ApplicationCommand::TaskDetail(
        crate::ui::task_detail::Command::SubmitInterruptedGuidance {
            ticket: key.into(),
            draft: "Use the existing implementation direction.".into(),
            binding,
        },
    ));
    let Screen::Connected(project) = &app.screen else {
        unreachable!()
    };
    assert!(
        !project
            .task_chats
            .messages
            .get(key)
            .is_some_and(|messages| {
                messages
                    .iter()
                    .any(|message| message.role == crate::domain::ChatRole::User)
            })
    );
    assert!(!project.active_implementations.contains_key(key));
}
