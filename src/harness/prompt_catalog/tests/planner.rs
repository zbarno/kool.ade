use super::*;

fn planner_v4_output() -> String {
    serde_json::json!({
        "proposedQuestions": [{
            "decisionSubject": "Authentication mode",
            "decisionDomain": "Security",
            "originRequirementIds": ["REQ-1"],
            "category": "Security",
            "priority": "Blocking",
            "question": "Which authentication mode should the feature use?",
            "reason": "The interface contract depends on identity guarantees.",
            "options": [
                {"id":"session", "label":"Session cookie", "tradeoffs":"Requires server state."},
                {"id":"token", "label":"Bearer token", "tradeoffs":"Requires token storage."}
            ],
            "recommendedOptionId": "session",
            "noAnswerImpact": "The authentication contract remains unresolved.",
            "evidenceRefs": ["e1"],
            "assumptionIfDeferred": null,
            "dependsOnQuestionIds": []
        }],
        "resolvedQuestions": [],
        "draftChanges": [],
        "readiness": {
            "ready": false,
            "blockers": ["Authentication mode is unresolved."],
            "evidence": ["e1"],
            "assessedAxes": ["security", "testing"],
            "acceptanceTests": [{"requirementId":"REQ-1", "testRef":"tests/auth_contract.rs"}]
        }
    })
    .to_string()
}

#[test]
fn planner_v4_accepts_typed_question_and_readiness_contract() {
    let output = validate_output_with_context(
        PromptRole::Planner,
        &planner_v4_output(),
        &OutputValidationContext {
            evidence_ids: ["e1".to_owned()].into(),
            required_requirements: vec!["REQ-1".into()],
            ..Default::default()
        },
    )
    .unwrap();
    assert!(matches!(output, RoleOutputV1::PlannerV3(_)));
}

#[test]
fn planner_v4_rejects_unknown_evidence_and_invalid_recommendation() {
    let mut output: serde_json::Value = serde_json::from_str(&planner_v4_output()).unwrap();
    output["proposedQuestions"][0]["evidenceRefs"] = serde_json::json!(["not-in-manifest"]);
    assert!(validate_output(PromptRole::Planner, &output.to_string(), None).is_err());

    output["proposedQuestions"][0]["evidenceRefs"] = serde_json::json!(["e1"]);
    output["proposedQuestions"][0]["recommendedOptionId"] = serde_json::json!("missing");
    assert!(validate_output(PromptRole::Planner, &output.to_string(), None).is_err());
}

#[test]
fn planner_v4_cannot_invent_requirement_ids_outside_the_active_plan() {
    let context = OutputValidationContext {
        evidence_ids: ["e1".to_owned()].into(),
        required_requirements: vec!["REQ-2".into()],
        ..Default::default()
    };
    assert!(
        validate_output_with_context(PromptRole::Planner, &planner_v4_output(), &context).is_err()
    );
}

#[test]
fn planner_v4_resolves_only_current_questions_with_manifest_evidence() {
    let uid = uuid::Uuid::new_v4().to_string();
    let mut output: serde_json::Value = serde_json::from_str(&planner_v4_output()).unwrap();
    output["resolvedQuestions"] = serde_json::json!([{
        "questionUid": uid.clone(),
        "decision": "Reuse the existing response envelope",
        "rationale": "The repository evidence documents the established interface.",
        "selectedOptionId": "session",
        "evidenceRefs": ["e1"]
    }]);
    let context = OutputValidationContext {
        evidence_ids: ["e1".to_owned()].into(),
        allowed_question_uids: [uid.clone()].into(),
        ..Default::default()
    };
    assert!(
        validate_output_with_context(PromptRole::Planner, &output.to_string(), &context).is_ok()
    );

    let invalid_context = OutputValidationContext {
        allowed_question_uids: Default::default(),
        ..context
    };
    assert!(
        validate_output_with_context(PromptRole::Planner, &output.to_string(), &invalid_context)
            .is_err()
    );
}

#[test]
fn assigned_planner_permissions_match_the_manifest_and_leave_context_only_plans_intact() {
    let mut input = base(
        PromptRole::PlannerV8,
        RolePayloadV1::PlannerOpportunity {
            open_questions: vec![],
            previous_answers: vec![],
            research_evidence: vec![],
            requested_scope: "Assess the plan against its assigned checkout".into(),
            opportunity_origin: None,
            existing_support_evidence: vec![],
            workaround: None,
            user_value: None,
            confidentiality_class: EvidenceConfidentiality::WorkspacePrivate,
            concrete_target_repo: None,
        },
    );
    let ordinary = render(&input).unwrap();
    let assigned = render_assigned_planner(&input).unwrap();
    assert!(ordinary.system.contains("Permissions: no_tools;"));
    assert!(
        assigned
            .system
            .contains("Permissions: assigned_task_workspace; bounded_repository_tools;")
    );
    for prompt in [&ordinary, &assigned] {
        assert_eq!(
            validate_prompt_manifest(&prompt.manifest).unwrap(),
            PromptRole::PlannerV8
        );
    }
    assert_ne!(
        ordinary.manifest.identity_sha256(),
        assigned.manifest.identity_sha256()
    );

    input.role = PromptRole::Manager;
    assert!(render_assigned_planner(&input).is_err());
}

#[test]
fn assigned_planner_preserves_acceptance_evidence_beyond_the_short_field_limit() {
    let acceptance_criteria =
        "AC-020: retain the complete acceptance criteria in planner evidence.";
    let mut input = base(
        PromptRole::PlannerV8,
        RolePayloadV1::PlannerOpportunity {
            open_questions: vec![],
            previous_answers: vec![],
            research_evidence: vec!["e1".into()],
            requested_scope: "Assess the full assigned feature specification".into(),
            opportunity_origin: None,
            existing_support_evidence: vec![],
            workaround: None,
            user_value: None,
            confidentiality_class: EvidenceConfidentiality::WorkspacePrivate,
            concrete_target_repo: None,
        },
    );
    input.evidence_manifest[0].content =
        format!("{}\n{acceptance_criteria}", "x".repeat(20 * 1024));

    let rendered = render_assigned_planner(&input).expect("complete bounded evidence renders");
    assert!(rendered.user.contains(acceptance_criteria));
}

#[test]
fn planner_accepts_question_context_just_over_the_old_limit() {
    let payload = RolePayloadV1::PlannerOpportunity {
        open_questions: vec!["x".repeat(4108)],
        previous_answers: vec![],
        research_evidence: vec![],
        requested_scope: "Assess the plan".into(),
        opportunity_origin: None,
        existing_support_evidence: vec![],
        workaround: None,
        user_value: None,
        confidentiality_class: EvidenceConfidentiality::WorkspacePrivate,
        concrete_target_repo: None,
    };

    validate_payload(&payload).expect("the complete assigned question context is within bounds");
}

#[test]
fn planner_rejects_question_context_over_the_expanded_limit() {
    let payload = RolePayloadV1::PlannerOpportunity {
        open_questions: vec!["x".repeat(8 * 1024 + 1)],
        previous_answers: vec![],
        research_evidence: vec![],
        requested_scope: "Assess the plan".into(),
        opportunity_origin: None,
        existing_support_evidence: vec![],
        workaround: None,
        user_value: None,
        confidentiality_class: EvidenceConfidentiality::WorkspacePrivate,
        concrete_target_repo: None,
    };

    assert!(validate_payload(&payload).is_err());
}

#[test]
fn decomposer_scope_accepts_complete_large_plan_and_enforces_its_own_bound() {
    let payload = RolePayloadV1::Decomposer {
        approved_plan_hash: "a".repeat(64),
        approved_scope: "{\"approved_plan\":\"".to_owned() + &"x".repeat(35 * 1024) + "\"}",
    };
    validate_payload(&payload).expect("the complete 35 KiB approved plan scope is accepted");

    let oversized = RolePayloadV1::Decomposer {
        approved_plan_hash: "a".repeat(64),
        approved_scope: "x".repeat(96 * 1024 + 1),
    };
    assert!(validate_payload(&oversized).is_err());

    let planner_scope = RolePayloadV1::PlannerOpportunity {
        open_questions: vec![],
        previous_answers: vec![],
        research_evidence: vec![],
        requested_scope: "x".repeat(16 * 1024 + 1),
        opportunity_origin: None,
        existing_support_evidence: vec![],
        workaround: None,
        user_value: None,
        confidentiality_class: EvidenceConfidentiality::WorkspacePrivate,
        concrete_target_repo: None,
    };
    assert!(validate_payload(&planner_scope).is_err());
}

#[test]
fn planner_v8_uses_the_same_typed_readiness_contract() {
    let output = validate_output_with_context(
        PromptRole::PlannerV8,
        &planner_v4_output(),
        &OutputValidationContext {
            evidence_ids: ["e1".to_owned()].into(),
            required_requirements: vec!["REQ-1".into()],
            ..Default::default()
        },
    )
    .unwrap();
    assert!(matches!(output, RoleOutputV1::PlannerV3(_)));
}

#[test]
fn planner_v8_keeps_new_question_ids_application_owned() {
    assert!(
        PromptRole::PlannerV8
            .system()
            .contains("proposedQuestions must never contain id or questionUid")
    );
    assert!(
        PromptRole::PlannerV8
            .system()
            .contains("questionUid is permitted only in resolvedQuestions")
    );
    assert!(
        PromptRole::PlannerV8
            .system()
            .contains("Every schema limit is strict")
    );
    assert!(
        PromptRole::PlannerV8
            .system()
            .contains("decisionDomain ≤256")
    );
    let mut output: serde_json::Value =
        serde_json::from_str(&planner_v4_output()).expect("planner fixture is valid JSON");
    output["proposedQuestions"][0]["questionUid"] =
        serde_json::json!("00000000-0000-4000-8000-000000000001");
    assert!(
        validate_output_with_context(
            PromptRole::PlannerV8,
            &output.to_string(),
            &OutputValidationContext {
                evidence_ids: ["e1".to_owned()].into(),
                required_requirements: vec!["REQ-1".into()],
                ..Default::default()
            }
        )
        .is_err()
    );
}
