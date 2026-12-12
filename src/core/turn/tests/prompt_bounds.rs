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
    let contract = "# CHG-004: Approved current contract\n\nThe exact agreed outcome.\n";
    inputs.state.active_feature = Some(("CHG-004".into(), contract.into()));
    inputs
        .state
        .active_features
        .push(("CHG-004".into(), contract.into()));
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
    inputs.purpose = crate::core::workflow::TurnPurpose::ReviewForGeneration;
    let sink = Arc::new(std::sync::Mutex::new(None));
    let controller = TurnController::start(
        inputs,
        Box::new(CaptureHarness {
            raw: canned_raw("Review the approved contract afresh."),
            sink: sink.clone(),
        }),
    );
    let _ = drain(&controller);
    let captured = sink.lock().unwrap();
    let prompt = captured
        .as_ref()
        .expect("review request reached the harness");
    assert!(prompt.contains("# CHG-004: Approved current contract"));
    assert!(
        prompt.contains("Make a fresh assessment from the exact current approved feature contract")
    );
    assert!(prompt.contains("Treat any prior interview readiness value, generic pause, or task-generation operational status as stale bookkeeping"));
    assert!(
        prompt
            .contains("ready_for_tasks=false only when a concrete unresolved blocker is supported")
    );
    assert!(!prompt.contains("Stale readiness from a generic pause"));
    assert!(!prompt.contains("A previous operational pause was recorded as if it were a finding."));
    drop(captured);
    let _ = std::fs::remove_dir_all(dir);
}
