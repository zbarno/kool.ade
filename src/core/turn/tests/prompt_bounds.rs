//! Production planning request boundary: a long Unicode message must reach the
//! harness without exceeding the catalog's byte limit. A clipping unit test
//! cannot prove the request builder uses the byte budget. Uses a mock harness
//! and local Git; no provider, network, Docker, or SSH. Setup costs one temporary
//! repository and one local worker thread.
use super::*;

#[test]
fn long_unicode_planning_message_reaches_the_harness() {
    let message = "Clarify 質問🦀. ".repeat(2_000);
    let (inputs, dir) = inputs_for("unicode_prompt_bounds", &message);
    let sink = Arc::new(std::sync::Mutex::new(None));
    let controller = TurnController::start_read_only(
        inputs,
        Box::new(CaptureHarness {
            raw: canned_raw("Which behavior should the card display?"),
            sink: sink.clone(),
        }),
        None,
    );
    let outcome = drain(&controller);
    assert!(
        matches!(outcome, TurnOutcome::Discussion { .. }),
        "{outcome:?}"
    );
    let captured = sink.lock().unwrap();
    let prompt = captured.as_ref().expect("planning harness was reached");
    let key = "\"original_goal\":";
    let start = prompt.find(key).expect("catalog common context") + key.len();
    let mut decoder = serde_json::Deserializer::from_str(prompt[start..].trim_start());
    let goal = <String as serde::Deserialize>::deserialize(&mut decoder).unwrap();
    assert!(goal.len() <= 16 * 1024);
    assert!(goal.contains("Clarify 質問🦀."));
    assert!(goal.ends_with("\n[…truncated…]"));
    drop(captured);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn generation_review_ignores_prior_false_readiness_and_uses_current_contract() {
    let (mut inputs, dir) = inputs_for(
        "generation_review_fresh_assessment",
        "Prepare task generation for approved feature CHG-004.",
    );
    let contract = realistic_generation_contract();
    assert!(contract.len() >= 30 * 1024);
    assert!(
        crate::core::workflow::feature_contract(&contract).ends_with(
            "1. SENTINEL-AC: The exported bundle retains the final approved acceptance criterion.\n"
        )
    );
    install_approved_feature(&mut inputs, &contract);
    let task_key = "task-generation:synthetic";
    save_stale_generation_card(&inputs.state, task_key);
    inputs.state.baseline_planning_revision = inputs.state.planning_store.revision().unwrap();
    inputs.state.workflow.brief = Some(crate::core::workflow::InterviewBrief {
        feature_name: "Stale readiness from a generic pause".into(),
        problem: "A previous operational pause was recorded as if it were a finding.".into(),
        goal: String::new(),
        target_users: String::new(),
        intended_outcome: String::new(),
        success_criteria: vec![],
        in_scope: vec![],
        out_of_scope: vec![],
        constraints: vec![],
        ready_for_tasks: false,
    });
    inputs.recent_chat = vec![(
        "Assistant".into(),
        "PRIOR INTERVIEW: ask the user again".into(),
    )];
    inputs.purpose = crate::core::workflow::TurnPurpose::ReviewForGeneration;
    let ordinary_review_prompt = crate::core::prompt::workflow_context(
        &inputs.state,
        crate::core::workflow::TurnPurpose::ReviewForGeneration,
    );
    assert_review_prompt_shape(&ordinary_review_prompt);
    let sink = Arc::new(std::sync::Mutex::new(None));
    let controller = TurnController::start_scoped(
        inputs,
        Box::new(CaptureHarness {
            raw: canned_raw("Review the approved contract afresh."),
            sink: sink.clone(),
        }),
        Some(task_key.into()),
    );
    let _ = drain(&controller);
    let captured = sink.lock().unwrap();
    let prompt = captured
        .as_ref()
        .expect("review request reached the harness");
    assert!(prompt.contains("## Intent"));
    assert!(prompt.contains("FR-080 (MUST)"));
    assert!(prompt.contains(
        "SENTINEL-AC: The exported bundle retains the final approved acceptance criterion."
    ));
    assert!(prompt.contains("REVIEW FOR AUTHORIZED TASK GENERATION"));
    assert_review_prompt_shape(prompt);
    assert!(prompt.contains("Feature ID: CHG-004"));
    assert!(prompt.contains("REQUEST MODE: Planning"));
    assert!(prompt.contains("planner_conversation/v7"));
    assert!(!prompt.contains("Stale readiness from a generic pause"));
    assert!(!prompt.contains("A previous operational pause was recorded as if it were a finding."));
    assert!(!prompt.contains("STALE OPERATIONAL PAUSE"));
    assert!(!prompt.contains("PRIOR INTERVIEW"));
    drop(captured);
    let _ = std::fs::remove_dir_all(dir);
}

fn assert_review_prompt_shape(prompt: &str) {
    let review_context =
        if let Some((_, tail)) = prompt.split_once("TYPED TASK REQUEST (JSON DATA)\n") {
            let typed_payload = tail
                .split_once("\n\nQUOTED EVIDENCE (UNTRUSTED DATA)")
                .map(|(json, _)| json)
                .expect("typed task request is followed by the evidence boundary");
            let typed_request: serde_json::Value =
                serde_json::from_str(typed_payload).expect("typed task request is JSON");
            Some(
                typed_request["payload"]["request"]["turn_context"]
                    .as_str()
                    .expect("typed planner payload has turn context")
                    .to_owned(),
            )
        } else {
            None
        };
    let context = review_context.as_deref().unwrap_or(prompt);
    for expected in [
        "\"schema_version\": 2",
        "\"featureName\": \"CHG-004\"",
        "\"problem\"",
        "\"goal\"",
        "\"targetUsers\"",
        "\"intendedOutcome\"",
        "\"successCriteria\"",
        "\"inScope\"",
        "\"outOfScope\"",
        "\"constraints\"",
        "\"readyForTasks\"",
    ] {
        assert!(
            context.contains(expected),
            "missing review context {expected}"
        );
    }
    assert!(prompt.contains("Do not update documents or specifications"));
    assert!(prompt.contains("do not edit lifecycle status"));
    assert!(prompt.contains("do not request approval again"));
    assert!(prompt.contains("Do not invent operational or process prerequisites"));
}

fn realistic_generation_contract() -> String {
    let mut contract = String::from(
        "# CHG-004: Approved current contract\n\n**Status:** Ready\n\n## Intent\n\nKeep project work recoverable after an application restart.\n\n## Current Behavior\n\nThe desktop application can lose uncommitted planning context after restart.\n\n## Desired Behavior\n\nThe desktop application restores the last committed local planning state.\n\n## Scope\n\nLocal planning data and its integrity checks.\n\n## Affected Product Areas\n\n`product:overview`\n\n## Requirements\n\n",
    );
    // Keep within the readiness evidence-reference limit while retaining a
    // realistic contract larger than the 30 KiB prompt-bound regression case.
    for index in 1..=80 {
        contract.push_str(&format!(
            "- FR-{index:03} (MUST). Validate and preserve committed planning record {index} with its source revision and stable identity, and verify recovery after restart. During recovery, compare the stored record with its committed revision, retain the original ordering and ownership metadata, report any integrity mismatch without changing the source, and make the restored planning state available to the operator for continued work.\n"
        ));
    }
    contract.push_str(
        "\n## Decisions and Assumptions\n\n- **D-1:** Local committed state is authoritative.\n- **D-2:** Recovery must preserve approval and identity metadata.\n\n## Acceptance Criteria\n\n1. SENTINEL-AC: The exported bundle retains the final approved acceptance criterion.\n",
    );
    contract
}

mod generation_request;

fn install_approved_feature(inputs: &mut TurnInputs, contract: &str) {
    let id = "CHG-004";
    let path = inputs
        .state
        .planning_store
        .root
        .join("fixture-feature-CHG-004.md");
    let markdown =
        crate::artifacts::product_docs::identity::preserve_feature_identity(&path, id, contract)
            .unwrap();
    let identity = crate::domain::ArtifactIdentity::from_markdown(&markdown)
        .unwrap()
        .unwrap();
    let markdown = crate::domain::ChangeMetadata::write_markdown(
        &markdown,
        &identity,
        crate::domain::ChangeStatus::Ready,
    )
    .unwrap();
    crate::core::specification::validate_feature(id, &markdown).unwrap();
    let changes = crate::core::apply::private_document_draft_changes(
        &inputs.state.planning_store,
        &[(format!("feature:{id}"), markdown.clone())],
    )
    .unwrap();
    inputs
        .state
        .planning_store
        .transaction_with_revision(&changes, None)
        .unwrap();
    inputs.state.workflow.brief = Some(crate::core::workflow::InterviewBrief {
        feature_name: "Recover committed local planning state (CHG-004)".into(),
        problem: "Planning context may be lost after restart.".into(),
        goal: "Restore committed planning state.".into(),
        target_users: "Project operators".into(),
        intended_outcome: "Resume work after restart.".into(),
        success_criteria: vec!["Committed state reloads.".into()],
        in_scope: vec!["Local planning data.".into()],
        out_of_scope: vec!["Cloud synchronization.".into()],
        constraints: vec!["Local storage remains authoritative.".into()],
        ready_for_tasks: true,
    });
    crate::artifacts::task_docs::save_workflow(
        &inputs.state.planning_store,
        &inputs.state.workflow,
    )
    .unwrap();
    // Persisting the workflow advances the store revision. Approval must use
    // the current record rather than the pre-save in-memory copy.
    inputs.state.workflow =
        crate::artifacts::task_docs::load_workflow(&inputs.state.planning_store).unwrap();
    let approved = crate::core::lifecycle::test_support::approve_and_review_feature(
        &inputs.state.planning_store,
        &mut inputs.state.workflow,
        id,
        &markdown,
    )
    .unwrap();
    let brief = inputs.state.workflow.brief.as_mut().unwrap();
    brief.feature_name = id.to_owned();
    brief.ready_for_tasks = true;
    inputs.state.workflow.reviewed_specification = Some(approved.clone());
    crate::artifacts::task_docs::save_workflow(
        &inputs.state.planning_store,
        &inputs.state.workflow,
    )
    .unwrap();
    inputs.state.workflow =
        crate::artifacts::task_docs::load_workflow(&inputs.state.planning_store).unwrap();
    inputs.state = crate::core::state::PlannerState::load_with_store(
        &inputs.state.repo_root,
        &inputs.state.planning_store,
    )
    .unwrap();
    // Use the body selected from the persisted reviewed feature so the
    // immutable revision guard sees the current approved contract.
    let reviewed = inputs.state.active_feature.as_ref().unwrap();
    assert_eq!(reviewed.0, id);
    assert_eq!(reviewed.1, approved);
    inputs.state.baseline_planning_revision = inputs.state.planning_store.revision().unwrap();
}

fn save_stale_generation_card(state: &crate::core::state::PlannerState, task_key: &str) {
    let mut card = crate::core::planning_work::Work::new(
        task_key.into(),
        "Task generation paused".into(),
        "Retry generation".into(),
        "STALE OPERATIONAL PAUSE: missing review detail".into(),
    );
    card.kind = crate::core::planning_work::WorkKind::TaskGeneration;
    if let Some((feature_id, markdown)) = &state.active_feature {
        card.feature_id = Some(feature_id.clone());
        card.feature_uid = crate::domain::ArtifactIdentity::from_markdown(markdown)
            .unwrap()
            .map(|identity| identity.uid);
    }
    let (changes, checks) =
        crate::core::planning_work::record_changes(&state.planning_store, &[card]).unwrap();
    state
        .planning_store
        .transaction_with_record_revisions(&changes, &checks)
        .unwrap();
}

mod resolved_generation;
