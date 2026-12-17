use super::*;

#[test]
fn report_migration_and_blocker_classification_use_typed_cause() {
    let old = r#"{"status":"blocked","summary":"The old report lacks a disposition.","acceptance_criteria":[],"verification":[],"remaining":["Adjudicator: review"]}"#;
    let migrated = parse_report(old).unwrap();
    assert!(external_blocker(&migrated));

    let current = r#"{"schemaVersion":1,"status":"blocked","blocker_disposition":"machine_repair","summary":"Display test needs a code fix.","acceptance_criteria":[],"verification":[],"remaining":["Operator: run the display workstation test"]}"#;
    assert!(!external_blocker(&parse_report(current).unwrap()));

    let invalid_current = r#"{"schemaVersion":1,"status":"blocked","summary":"Missing required type.","acceptance_criteria":[],"verification":[],"remaining":[]}"#;
    assert!(parse_report(invalid_current).is_err());
}

#[test]
fn implementation_prompt_contract_matches_exact_parser_keys_and_ticket_evidence() {
    let contract = required_response_shape();
    assert!(contract.contains("exactly these top-level keys: schemaVersion, status, blocker_disposition, summary, acceptance_criteria, verification, remaining, human_choices"));
    assert!(contract.contains("exactly these keys: criterion and evidence"));
    assert!(contract.contains("Copy criterion text verbatim from the ticket"));

    let ticket = "## Acceptance criteria\n- Keep command deadlines unchanged";
    let report = parse_report(
        r#"{"schemaVersion":2,"status":"complete","blocker_disposition":"none","summary":"The timeout contract is preserved.","acceptance_criteria":[{"criterion":"Keep command deadlines unchanged","evidence":"The command request keeps the supplied timeout_seconds value."}],"verification":["cargo test --locked"],"remaining":[],"human_choices":[]}"#,
    )
    .unwrap();
    validate_report(&report, ticket).unwrap();

    let wrong_item_keys = r#"{"schemaVersion":2,"status":"complete","blocker_disposition":"none","summary":"Done.","acceptance_criteria":[{"criterion":"Keep command deadlines unchanged","proof":"deadline retained"}],"verification":["cargo test"],"remaining":[],"human_choices":[]}"#;
    assert!(parse_report(wrong_item_keys).is_err());
}

#[test]
fn report_v2_carries_dynamic_issue_choices_and_v1_defaults_empty() {
    let current = r#"{"schemaVersion":2,"status":"blocked","blocker_disposition":"human_action","summary":"Published history conflicts with this task's footprint.","acceptance_criteria":[],"verification":[],"remaining":["Adjudicator: select the policy."],"human_choices":[{"id":"effective-base","label":"Use the published base","meaning":"Compare against the actual branch starting point.","consequence":"The counted files include earlier published work."},{"id":"rewrite-rule","label":"Correct the footprint rule","meaning":"Measure only files added for this task.","consequence":"The written acceptance rule changes."}]}"#;
    let parsed = parse_report(current).unwrap();
    assert_eq!(parsed.human_choices.len(), 2);
    assert!(validate_human_choices(&parsed).is_ok());
    let detail = external_blocker_detail(&parsed, Path::new("report.json"));
    assert!(detail.contains("Use the published base"));
    assert!(detail.contains("The counted files include earlier published work."));

    let legacy = parse_report(r#"{"schemaVersion":1,"status":"blocked","blocker_disposition":"human_action","summary":"Needs a person.","acceptance_criteria":[],"verification":[],"remaining":["Owner: wait for reset"]}"#).unwrap();
    assert!(legacy.human_choices.is_empty());
}

#[test]
fn missing_sandbox_dependencies_are_environment_blockers() {
    let text = r#"{"schemaVersion":2,"status":"blocked","blocker_disposition":"environment_prerequisite","summary":"The sandbox has no npm cache and networking is disabled.","acceptance_criteria":[],"verification":["npm ci"],"remaining":["Seed the npm cache, then rerun frontend checks."],"human_choices":[]}"#;
    let report = parse_report(text).unwrap();
    assert!(external_blocker(&report));
    let detail = external_blocker_detail(&report, Path::new("report.json"));
    assert!(detail.starts_with("## Waiting for environment"));
    assert!(detail.contains("Seed the npm cache"));
    assert!(detail.contains("resume implementation"));
}

#[test]
fn strict_report_validation_and_guidance_require_string_arrays() {
    let contract = response_contract();
    for guidance in [
        "Pending application-owned mandatory final verification, fresh independent review, QA, or publication alone is not an environment prerequisite, machine repair, or human action.",
        "report complete with blocker_disposition `none` and `remaining: []`",
        "list the actual focused commands in verification and their observed outcomes in summary",
        "Do not claim application-owned checks passed unless results were provided.",
        "`verification` and `remaining` must each be JSON arrays of plain strings",
        "do not use objects, maps, or command/result records",
        "Verification entries must be exact runnable commands only",
        "no pass/fail annotations, output, or broker tools",
        "Do not strip, split, or silently omit an invalid entry",
        "A complete implementation report must include at least one runnable, read-only, focused check",
        "Do not report formatting commands that write files, or `git diff --check`",
        "Make edits in a separate tool call from checks",
        "replace it with an actual test and filter from this repository",
        "confirm at least one test executed",
        "this example is illustrative only",
        "For Rust, verification entries may use `cargo check --locked --offline --tests`",
        "`cargo test --locked --offline --lib` followed by a real filter for an existing test",
        "Never include placeholder text in a verification command",
        "`koolade_dependency` is only the application broker for locked-package restoration",
        "does not grant offline verification approval",
        "Obtain that approval separately before running offline checks",
        "report an environment prerequisite and do not edit source, tests, or package files",
        "During intermediate corrections, do not repeat successful mandatory full-suite checks when inputs are unchanged",
        "Reconciliation reports may use an empty verification array",
        r#""verification": ["cargo test --locked --offline --lib parser::tests::accepts_input"]"#,
    ] {
        assert!(contract.contains(guidance), "missing guidance: {guidance}");
    }

    let valid = r#"{"schemaVersion":2,"status":"blocked","blocker_disposition":"machine_repair","summary":"A test failed.","acceptance_criteria":[],"verification":["cargo test --locked"],"remaining":["Fix the failing test."],"human_choices":[]}"#;
    let report = parse_report(valid).unwrap();
    assert_eq!(report.verification, ["cargo test --locked"]);
    assert_eq!(report.remaining, ["Fix the failing test."]);

    let object_entry = r#"{"schemaVersion":2,"status":"blocked","blocker_disposition":"machine_repair","summary":"A test failed.","acceptance_criteria":[],"verification":[{"command":"cargo test --locked","result":"failed"}],"remaining":[],"human_choices":[]}"#;
    assert!(parse_report(object_entry).is_err());
}

#[test]
fn report_guidance_does_not_treat_a_partial_slice_as_a_machine_blocker() {
    let contract = response_contract();
    assert!(
        contract.contains(
            "Keep working through every feasible acceptance criterion in this assignment"
        )
    );
    assert!(contract.contains("missing work or completing only one slice is not a blocker"));
    assert!(contract.contains("preserve genuine blockers and stop conditions"));
    assert!(
        contract.contains(
            "preserve concise evidence for failed test assumptions in the partial handoff"
        )
    );
}

#[test]
fn native_report_verification_rejects_annotations_and_broker_tools_before_planning() {
    let entries = [
        "cargo check --locked --offline --tests — passed",
        "cargo test --lib — passed: 3 synthetic tests, 0 failed",
        "koolade_dependency cargo fetch --locked --offline — prepared synthetic cache; verified 3 synthetic crates",
    ];
    for entry in entries {
        let json = serde_json::json!({
            "schemaVersion": 2,
            "status": "complete",
            "blocker_disposition": "none",
            "summary": "Checks completed.",
            "acceptance_criteria": [{"criterion": "Implement the change", "evidence": "Implemented."}],
            "verification": [entry],
            "remaining": [],
            "human_choices": []
        });
        let report = parse_report(&json.to_string()).unwrap();
        let assert_rejected = |result: anyhow::Result<()>| {
            let error = result.unwrap_err().to_string();
            assert!(error.contains("exact runnable command"), "{error}");
            assert!(error.contains("Put outcomes in summary"), "{error}");
            assert!(
                !error.contains(entry),
                "raw untrusted entry leaked: {error}"
            );
        };
        assert_rejected(validate_report(&report, ""));
        assert_rejected(validate_reconciliation_report(&report, ""));
    }
}

#[test]
fn native_report_verification_keeps_valid_quoted_scoped_commands_and_allows_empty() {
    let quoted = "cd -- 'Source — App' && cargo test --locked --offline --lib";
    let valid = serde_json::json!({
        "schemaVersion": 2,
        "status": "complete",
        "blocker_disposition": "none",
        "summary": "The scoped test passed.",
        "acceptance_criteria": [{"criterion": "Implement the change", "evidence": "Implemented."}],
        "verification": [quoted],
        "remaining": [],
        "human_choices": []
    });
    let report = parse_report(&valid.to_string()).unwrap();
    validate_report(&report, "").unwrap();
    assert_eq!(report.verification, [quoted]);

    let dashed_option = serde_json::json!({
        "schemaVersion": 2,
        "status": "complete",
        "blocker_disposition": "none",
        "summary": "An option value includes a Unicode dash.",
        "acceptance_criteria": [{"criterion": "Implement the change", "evidence": "Implemented."}],
        "verification": ["printf -- 'value — passed'"],
        "remaining": [],
        "human_choices": []
    });
    let report = parse_report(&dashed_option.to_string()).unwrap();
    validate_report(&report, "").unwrap();

    let empty = serde_json::json!({
        "schemaVersion": 2,
        "status": "complete",
        "blocker_disposition": "none",
        "summary": "The application owns mandatory gates.",
        "acceptance_criteria": [{"criterion": "Implement the change", "evidence": "Implemented."}],
        "verification": [],
        "remaining": [],
        "human_choices": []
    });
    let report = parse_report(&empty.to_string()).unwrap();
    assert!(validate_report(&report, "").is_err());
    validate_reconciliation_report(&report, "").unwrap();
}

#[test]
fn blocker_guidance_does_not_seed_issue_specific_remedies() {
    let instructions = feasibility_preflight().to_ascii_lowercase();
    for unrelated_remedy in [
        "realized footprint",
        "revise the predicate",
        "history repair",
        "quota",
    ] {
        assert!(
            !instructions.contains(unrelated_remedy),
            "shared blocker guidance must not seed {unrelated_remedy}"
        );
    }
    assert!(instructions.contains("derive any decision options only from this task's evidence"));
    assert!(instructions.contains("report a step instead of inventing choices"));
}

#[test]
fn legacy_null_fields_keep_issue_choices_for_the_generated_explanation() {
    let legacy = r#"{"status":"blocked","blocker_disposition":null,"summary":"The published file list conflicts with this task's frozen requirement.","acceptance_criteria":[],"verification":[],"remaining":["Adjudicator: pick exactly one remedy: (a) ratify the effective base; (b) reissue the footprint rule; (c) approve exemptions; or (d) authorize history repair."],"human_choices":null}"#;
    let report = parse_report(legacy).unwrap();
    assert_eq!(report.blocker_disposition, BlockerDisposition::HumanAction);
    assert!(report.human_choices.is_empty());
    assert_eq!(report.remaining.len(), 1);
    assert!(report.remaining[0].contains("ratify the effective base"));
}
