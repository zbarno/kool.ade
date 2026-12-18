use super::*;

const HOSTILE_TOKEN: &str = "src/hostile=private.rs";

/// Production boundary: validates the worker's JSON against its prompt
/// manifest, runs report preflight, formats correction feedback, then renders
/// the typed RepairWorker request. Parser tests cannot prove the diagnostic
/// survives that handoff or stays out of actionable fields. Setup uses a
/// temporary Git fixture; no Docker, network, or verification command runs.
#[test]
fn parsed_blocked_report_reaches_repair_request_with_compact_safe_audit() {
    let (fixture, head) = reviewed_fixture();
    let repo = fixture.path();
    std::fs::write(repo.join("src/fixture.rs"), "// fixture-only edit\n").unwrap();
    let direction = direction(&format!(
        "require-new-rust-tests repair-checklist item-1 src/primary.rs {HOSTILE_TOKEN} item-2 add focused recovery coverage"
    ));
    let wire = serde_json::json!({
        "schemaVersion": 2,
        "status": "blocked",
        "blocker_disposition": "machine_repair",
        "summary": "Synthetic source audit checkpoint.",
        "acceptance_criteria": [{
            "criterion": "Synthetic checklist item",
            "evidence": format!(
                "direction_item={DECISION_UID}/1 changed-path=src/primary.rs new-test=primary_regression the observed test covers behavior"
            )
        }],
        "verification": ["cargo test --no-run"],
        "remaining": ["Run the required regression suite."],
        "human_choices": []
    });
    let manifest = repair_manifest();
    let prepared = crate::core::implementation::verification::prepare::attempts::report::prepare(
        &runner(),
        &fixture.path().join("activity"),
        fixture.path().join("report.json"),
        crate::harness::HarnessOutcome {
            final_text: wire.to_string(),
            envelope: None,
            stderr_tail: String::new(),
        },
        Some(&manifest),
        1,
    )
    .unwrap();
    assert!(prepared.blocked_report);
    assert!(prepared.machine_repair_assignment);
    let blocked_report = prepared.blocked_report;
    let mut state: Implementation = serde_json::from_value(serde_json::json!({
        "ticket": "ticket-7",
        "task_uid": "00000000-0000-4000-8000-000000000021",
        "ticket_text": "Implement the approved ticket behavior.",
        "branch": "fix/blocked-report-repair",
        "base": "main",
        "base_commit": head.clone(),
        "task_repository": repo.to_string_lossy(),
        "task_repository_kind": "clone",
        "status": "implementing",
        "detail": "",
        "manager_repair_context": serde_json::to_value(repair(&head)).unwrap()
    }))
    .unwrap();
    let runner = runner();
    let result = crate::core::implementation::verification::prepare::attempts::verify::run(
        None,
        repo,
        &mut state,
        &runner,
        &repo.join("report.json"),
        1,
        None,
        None,
        Some(DECISION_UID),
        Some(&direction),
        crate::core::implementation::verification::prepare::attempts::verify::VerificationHandoff {
            delivered_known_failure_feedback: None,
            repair_lifecycle_task_uid: Some("00000000-0000-4000-8000-000000000010"),
            qa_correction_author: None,
            corrective_author: None,
            force_author_correction: false,
        },
        prepared.parsed,
    )
    .unwrap();
    let (detail, verification_failure, checklist_evidence_rejection) = match result {
        crate::core::implementation::verification::prepare::attempts::verify::ReportCheckResult::Failed {
            detail,
            verification_failure,
            checklist_evidence_rejection,
        } => (detail, verification_failure, checklist_evidence_rejection),
        _ => panic!("blocked report did not enter corrective feedback"),
    };
    assert!(!verification_failure);
    assert!(!checklist_evidence_rejection);
    assert!(detail.contains("Implementation blocked"));
    let mut feedback = String::new();
    crate::core::implementation::verification::prepare::attempts::feedback::append_correction_feedback(
        &mut feedback,
        1,
        "report",
        &detail,
        false,
        blocked_report,
    );
    let bounded = crate::core::implementation::verification::correction_context::bounded_diagnostic(
        &feedback,
    );
    assert!(bounded.contains("Item 1: src/primary.rs unchanged"));
    assert!(bounded.contains("cited path src/primary.rs unchanged; new-test binding rejected"));
    assert!(!bounded.contains(HOSTILE_TOKEN));

    let rendered =
        crate::core::implementation::verification::request::render_role_request_for_test(
            &state,
            bounded.clone(),
            None,
            crate::core::implementation::verification::request::DispatchContext {
                attempt: 2,
                verification_corrections: 0,
                machine_repair_assignment: true,
                force_author_correction: false,
                trusted_continuation_strategy: false,
                latest_decision_uid: Some(DECISION_UID),
                latest_direction: Some(&direction),
                confirmed_app_owned_gates: &[],
            },
        )
        .unwrap();
    let evidence_start = rendered.find("QUOTED EVIDENCE (UNTRUSTED DATA)").unwrap();
    let actionable = &rendered[..evidence_start];
    let typed_request = rendered
        .split("TYPED TASK REQUEST (JSON DATA)\n")
        .nth(1)
        .unwrap()
        .split("\n\nQUOTED EVIDENCE (UNTRUSTED DATA)\n")
        .next()
        .unwrap();
    let typed_request: serde_json::Value = serde_json::from_str(typed_request).unwrap();
    assert_eq!(typed_request["role"], "repair_worker");
    assert!(rendered.contains("Item 1: src/primary.rs unchanged"));
    assert!(rendered.contains("new-test binding rejected"));
    assert!(!actionable.contains(HOSTILE_TOKEN));
    assert!(!actionable.contains("hostile=private.rs"));
    assert!(rendered[evidence_start..].contains(HOSTILE_TOKEN));
}

fn repair_manifest() -> crate::harness::prompt_catalog::PromptManifest {
    use crate::harness::prompt_catalog::{PromptRole, RoleInputV1, RolePayloadV1};
    let role = PromptRole::RepairWorker;
    crate::harness::prompt_catalog::render(&RoleInputV1 {
        role,
        workspace_uid: "workspace-synthetic".into(),
        feature_uid: "feature-synthetic".into(),
        task_uid: Some("task-synthetic".into()),
        original_goal: "Implement a synthetic approved task.".into(),
        approved_spec_ref: Some("feature:synthetic".into()),
        approved_spec_hash: Some("a".repeat(64)),
        decision_refs: Vec::new(),
        evidence_manifest: Vec::new(),
        execution_policy_ref: "execution-policy/v1".into(),
        output_schema_version: role.output_schema_version().into(),
        payload: RolePayloadV1::Repair {
            assigned_blocking_findings: Vec::new(),
            latest_applicable_direction: None,
            approved_task_baseline: "Synthetic approved baseline.".into(),
            allowed_execution_tools: Vec::new(),
            force_author_correction: false,
            trusted_continuation_strategy: false,
        },
    })
    .unwrap()
    .manifest
}
