use super::*;

#[test]
fn code_reviewer_v4_rendered_contract_and_string_object_shapes_are_explicit() {
    let input = base(
        PromptRole::CodeReviewer,
        RolePayloadV1::Review {
            subject_revision: "frozen".into(),
            subject_hash: "a".repeat(64),
            author_run_id: "author".into(),
            reviewer_run_id: "reviewer".into(),
            author_session_id: Some("00000000-0000-4000-8000-000000000001".into()),
            reviewer_session_id: Some("00000000-0000-4000-8000-000000000002".into()),
            requirements_matrix: vec!["R1".into()],
            explicit_exclusions: vec![],
        },
    );
    let rendered = render(&input).unwrap();
    assert_eq!(rendered.manifest.role_version, "code_review/v4");
    for phrase in [
        "exact opaque requirement string",
        "`location` (string)",
        "`location_detail` (object)",
        "array of evidence ID strings",
        "review_unable",
        "at most 64 findings",
        "Do not edit code, force approval",
    ] {
        assert!(rendered.user.contains(phrase), "missing {phrase}");
    }

    let subject_hash = "a".repeat(64);
    let context = super::schemas::OutputValidationContext {
        expected_subject_hash: Some(&subject_hash),
        evidence_ids: ["verified-test-report-0".to_owned()].into(),
        required_requirements: vec!["R1".into()],
        ..Default::default()
    };
    let valid = serde_json::json!({
        "subject_hash": subject_hash,
        "examined_files": [],
        "tested_evidence_ids": ["verified-test-report-0"],
        "unexamined_areas": [],
        "pass": true,
        "outcome": "pass",
        "coverage": [{"requirement": "R1", "status": "pass", "evidence": ["verified-test-report-0"]}],
        "findings": [{
            "id": "F1",
            "requirement": "R1",
            "severity": "low",
            "category": "maintainability",
            "scope": "non_blocking",
            "location": "src/lib.rs:12",
            "location_detail": {"file": "src/lib.rs", "line_start": 12, "line_end": 12},
            "evidence": ["verified-test-report-0"],
            "repro": null,
            "proposed_correction": "Simplify the repeated helper logic.",
            "rationale": "The helper duplicates a small conversion and makes this path harder to maintain.",
            "affected_requirement_ids": ["R1"],
            "suggested_action": "follow_up"
        }],
        "untested": []
    });
    assert!(
        super::schemas::validate_output_with_context(
            PromptRole::CodeReviewer,
            &valid.to_string(),
            &context,
        )
        .is_ok()
    );

    let mut wrong_requirement = valid.clone();
    wrong_requirement["coverage"][0]["requirement"] = serde_json::json!({"text": "R1"});
    assert_string_map_type_error(&wrong_requirement, &context);

    let mut wrong_evidence = valid.clone();
    wrong_evidence["coverage"][0]["evidence"][0] =
        serde_json::json!({"id": "verified-test-report-0"});
    assert_string_map_type_error(&wrong_evidence, &context);

    let mut wrong_location = valid;
    wrong_location["findings"][0]["location"] = serde_json::json!({"file": "src/lib.rs"});
    assert_string_map_type_error(&wrong_location, &context);
}

#[test]
fn trusted_checklist_prompt_states_the_validated_observation_shape_and_bindings() {
    let mut input = base(
        PromptRole::CodeReviewer,
        RolePayloadV1::Review {
            subject_revision: "frozen".into(),
            subject_hash: "a".repeat(64),
            author_run_id: "author".into(),
            reviewer_run_id: "reviewer".into(),
            author_session_id: Some("00000000-0000-4000-8000-000000000001".into()),
            reviewer_session_id: Some("00000000-0000-4000-8000-000000000002".into()),
            requirements_matrix: vec![],
            explicit_exclusions: vec![],
        },
    );
    input.evidence_manifest = vec![EvidenceItem {
        id: "validated-repair-checklist-v1".into(),
        workspace_uid: input.workspace_uid.clone(),
        origin: EvidenceOrigin::Application,
        confidentiality: EvidenceConfidentiality::WorkspacePrivate,
        source: "application-validated checklist".into(),
        content: serde_json::json!({
            "validated_items": [
                {
                    "requirement_id": "direction_item=00000000-0000-4000-8000-000000000021/1",
                    "item_number": 1
                },
                {
                    "requirement_id": "direction_item=00000000-0000-4000-8000-000000000021/2",
                    "item_number": 2
                }
            ]
        })
        .to_string(),
    }];

    let rendered = render(&input).unwrap();
    for phrase in [
        "code_review/v4 JSON shape",
        "checklist_observation (object with exactly file, observation, and command string fields) is an optional field already declared",
        "even if user-template text says \"Do not add fields\"",
        "does not add fields to or change the code_review/v4 manifest",
        "The observation string must follow this literal template with the actual values substituted inside the string",
        "<direction_item marker>: <new-test name> is present in <file> and verified by <exact command>",
        "checklist-test-bindings-v1",
        "In each passing checklist row's evidence, cite checklist-test-bindings-v1",
        "verified-test-report-N chunk(s) whose contents identify the matched command, changed path, and test function name",
        "For each passing item separately, include at least one verified-test-report-N cited in that row in verdict-level tested_evidence_ids",
        "including fail and untested, cite validated-repair-checklist-v1",
        "Preserve the exact requirement strings and unique nonempty finding IDs",
        "Do not rerun or invent commands, observations, proof, or evidence references",
    ] {
        assert!(rendered.system.contains(phrase), "missing {phrase}");
    }
}

fn assert_string_map_type_error(
    value: &serde_json::Value,
    context: &super::schemas::OutputValidationContext<'_>,
) {
    let result = super::schemas::validate_output_with_context(
        PromptRole::CodeReviewer,
        &value.to_string(),
        context,
    );
    assert!(
        matches!(result, Err(error) if error.contains("invalid type: map, expected a string")),
        "expected string/map deserialization error"
    );
}
