use super::*;

#[test]
fn removed_manager_and_planner_manifests_are_unknown() {
    for role_version in [
        "manager/v2",
        "manager/v3",
        "manager/v4",
        "manager/v5",
        "manager/v6",
        "manager/v7",
        "planner/v2",
    ] {
        let manifest = PromptManifest {
            role_version: role_version.into(),
            system_template_sha256: "0".repeat(64),
            policy_template_sha256: "0".repeat(64),
            user_template_sha256: "0".repeat(64),
            output_schema_version: "obsolete".into(),
            privilege_profile: "obsolete".into(),
            confirmed_full_suite_gates: Vec::new(),
        };
        assert!(
            validate_prompt_manifest(&manifest)
                .unwrap_err()
                .contains("unknown prompt version"),
            "removed role {role_version} must not remain runtime-addressable"
        );
    }
}

#[test]
fn runtime_gate_metadata_does_not_change_serialized_prompt_identity() {
    let mut manifest = PromptManifest {
        role_version: "implementer/v1".into(),
        system_template_sha256: "a".repeat(64),
        policy_template_sha256: "b".repeat(64),
        user_template_sha256: "c".repeat(64),
        output_schema_version: "ImplementationReportV1".into(),
        privilege_profile: "assigned_task_workspace; bounded_repository_tools".into(),
        confirmed_full_suite_gates: Vec::new(),
    };
    let identity = manifest.identity_sha256();
    manifest.confirmed_full_suite_gates =
        vec![crate::harness::AppOwnedFullSuiteGate::NextestLockedAllTargets];

    assert_eq!(manifest.identity_sha256(), identity);
    assert!(
        serde_json::to_value(manifest)
            .unwrap()
            .get("confirmed_full_suite_gates")
            .is_none()
    );
}

#[test]
fn manager_v9_and_v10_manifests_remain_readable_beside_v11() {
    let legacy = render(&base(
        PromptRole::ManagerV9,
        RolePayloadV1::Manager {
            board_event_cursor: "cursor-1".into(),
            work_graph: vec![],
            unresolved_findings: vec![],
            latest_review_receipts: vec![],
            context_resolution: Vec::new(),
        },
    ))
    .unwrap()
    .manifest;
    assert_eq!(legacy.role_version, "manager/v9");
    assert_eq!(
        legacy.system_template_sha256,
        "06e0a9fdf0272b1c66b61c7f26642e71312735c15e840080efbc36f12a5432dc"
    );
    assert_eq!(
        validate_prompt_manifest(&legacy).unwrap(),
        PromptRole::ManagerV9
    );

    let version_ten = render(&base(
        PromptRole::ManagerV10,
        RolePayloadV1::Manager {
            board_event_cursor: "cursor-1".into(),
            work_graph: vec![],
            unresolved_findings: vec![],
            latest_review_receipts: vec![],
            context_resolution: Vec::new(),
        },
    ))
    .unwrap()
    .manifest;
    assert_eq!(version_ten.role_version, "manager/v10");
    assert_eq!(
        validate_prompt_manifest(&version_ten).unwrap(),
        PromptRole::ManagerV10
    );

    let current = render(&base(
        PromptRole::Manager,
        RolePayloadV1::Manager {
            board_event_cursor: "cursor-1".into(),
            work_graph: vec![],
            unresolved_findings: vec![],
            latest_review_receipts: vec![],
            context_resolution: Vec::new(),
        },
    ))
    .unwrap()
    .manifest;
    assert_eq!(current.role_version, "manager/v11");
}

#[test]
fn planner_v7_manifest_and_assigned_profile_remain_readable_beside_v8() {
    let payload = || RolePayloadV1::PlannerOpportunity {
        open_questions: vec![],
        previous_answers: vec![],
        research_evidence: vec![],
        requested_scope: "Assess the assigned planning context".into(),
        opportunity_origin: None,
        existing_support_evidence: vec![],
        workaround: None,
        user_value: None,
        confidentiality_class:
            crate::harness::prompt_catalog::EvidenceConfidentiality::WorkspacePrivate,
        concrete_target_repo: None,
    };
    let mut legacy = render(&base(PromptRole::PlannerV7, payload()))
        .unwrap()
        .manifest;
    assert_eq!(legacy.role_version, "planner/v7");
    assert_eq!(
        legacy.system_template_sha256,
        "6a3a4b3865456e444d9d87f3f91de3de5d5b14040476143ba94a0aa7377d8410"
    );
    legacy.privilege_profile =
        "assigned_task_workspace; bounded_repository_tools; propose_typed_actions_only".into();
    assert_eq!(
        validate_prompt_manifest(&legacy).unwrap(),
        PromptRole::PlannerV7
    );

    let mut current = render(&base(PromptRole::PlannerV8, payload()))
        .unwrap()
        .manifest;
    assert_eq!(current.role_version, "planner/v8");
    assert_eq!(
        current.system_template_sha256,
        "06cee89bb3332b96c99d7df4f4fba8906ed926d94ea0f0039443cbece21f944c"
    );
    current.privilege_profile =
        "assigned_task_workspace; bounded_repository_tools; propose_typed_actions_only".into();
    assert_eq!(
        validate_prompt_manifest(&current).unwrap(),
        PromptRole::PlannerV8
    );
}

#[test]
fn earlier_code_review_manifests_remain_readable_beside_v4() {
    let input = |role| {
        base(
            role,
            RolePayloadV1::Review {
                subject_revision: "base...head".into(),
                subject_hash: "c".repeat(64),
                author_run_id: "author-run".into(),
                reviewer_run_id: "reviewer-run".into(),
                author_session_id: Some("00000000-0000-4000-8000-000000000001".into()),
                reviewer_session_id: Some("00000000-0000-4000-8000-000000000002".into()),
                requirements_matrix: vec!["AC-1".into()],
                explicit_exclusions: vec![],
            },
        )
    };

    let v1 = render(&input(PromptRole::CodeReviewerV1)).unwrap().manifest;
    assert_eq!(v1.role_version, "code_review/v1");
    assert_eq!(
        validate_prompt_manifest(&v1).unwrap(),
        PromptRole::CodeReviewerV1
    );

    let v2 = render(&input(PromptRole::CodeReviewerV2)).unwrap().manifest;
    assert_eq!(v2.role_version, "code_review/v2");
    assert_eq!(
        validate_prompt_manifest(&v2).unwrap(),
        PromptRole::CodeReviewerV2
    );
    assert_ne!(v1.system_template_sha256, v2.system_template_sha256);

    let v3 = render(&input(PromptRole::CodeReviewerV3)).unwrap().manifest;
    assert_eq!(v3.role_version, "code_review/v3");
    assert_eq!(
        v3.system_template_sha256,
        "f9339f8b736644e7a8fe0f143c70c3967a7911d295ca966a5bfad7e4c0907055"
    );
    assert_eq!(
        v3.user_template_sha256,
        "2edd72cb0afb5e970aa89368113885362fe1f075ce5ecf109ac9626629d705d2"
    );
    assert_eq!(
        validate_prompt_manifest(&v3).unwrap(),
        PromptRole::CodeReviewerV3
    );
    assert_ne!(v2.user_template_sha256, v3.user_template_sha256);

    let v4 = render(&input(PromptRole::CodeReviewer)).unwrap().manifest;
    assert_eq!(v4.role_version, "code_review/v4");
    assert_ne!(v3.system_template_sha256, v4.system_template_sha256);
    assert_eq!(
        validate_prompt_manifest(&v4).unwrap(),
        PromptRole::CodeReviewer
    );
    assert_ne!(v3.user_template_sha256, v4.user_template_sha256);
}

#[test]
fn runtime_qa_v1_identity_remains_readable_beside_the_v2_evidence_role() {
    let input = |role| {
        base(
            role,
            RolePayloadV1::Review {
                subject_revision: "qa-run".into(),
                subject_hash: "c".repeat(64),
                author_run_id: "author".into(),
                reviewer_run_id: "reviewer".into(),
                author_session_id: Some("00000000-0000-4000-8000-000000000001".into()),
                reviewer_session_id: Some("00000000-0000-4000-8000-000000000002".into()),
                requirements_matrix: vec!["REQ-1".into()],
                explicit_exclusions: vec![],
            },
        )
    };

    let v1 = render(&input(PromptRole::RuntimeQaReviewer))
        .unwrap()
        .manifest;
    assert_eq!(v1.role_version, "runtime_qa/v1");
    assert_eq!(
        v1.system_template_sha256,
        "b7862c1e4510b0c4b25bbcabee0571ecc5bc10db8c5822bf119d76e060aa12f9"
    );
    assert_eq!(
        validate_prompt_manifest(&v1).unwrap(),
        PromptRole::RuntimeQaReviewer
    );

    let v2 = render(&input(PromptRole::RuntimeQaReviewerV2))
        .unwrap()
        .manifest;
    assert_eq!(v2.role_version, "runtime_qa/v2");
    assert_ne!(v2.system_template_sha256, v1.system_template_sha256);
    assert_ne!(v2.user_template_sha256, v1.user_template_sha256);
    assert_eq!(
        validate_prompt_manifest(&v2).unwrap(),
        PromptRole::RuntimeQaReviewerV2
    );

    let v3 = render(&input(PromptRole::RuntimeQaReviewerV3))
        .unwrap()
        .manifest;
    assert_eq!(v3.role_version, "runtime_qa/v3");
    assert_ne!(v3.system_template_sha256, v2.system_template_sha256);
    assert_ne!(v3.user_template_sha256, v2.user_template_sha256);
    assert_eq!(
        validate_prompt_manifest(&v3).unwrap(),
        PromptRole::RuntimeQaReviewerV3
    );
}

#[test]
fn runtime_qa_scenario_synthesizer_has_a_distinct_versioned_proposal_role() {
    let legacy = render(&base(
        PromptRole::RuntimeQaScenarioSynthesizerV1,
        RolePayloadV1::QaScenarioSynthesis {
            immutable_request_json: "{}".into(),
        },
    ))
    .unwrap()
    .manifest;
    assert_eq!(legacy.role_version, "runtime_qa_scenarios/v1");
    assert_eq!(
        legacy.system_template_sha256,
        "0e0641361405db2ed9226cef79b26a6f553ce84c6e2cd0b2f6b34e97a8a01a80"
    );
    assert_eq!(
        validate_prompt_manifest(&legacy).unwrap(),
        PromptRole::RuntimeQaScenarioSynthesizerV1
    );

    let prompt = base(
        PromptRole::RuntimeQaScenarioSynthesizer,
        RolePayloadV1::QaScenarioSynthesis {
            immutable_request_json: "{}".into(),
        },
    );
    let manifest = render(&prompt).unwrap().manifest;
    assert_eq!(manifest.role_version, "runtime_qa_scenarios/v2");
    assert_eq!(manifest.output_schema_version, "QaScenarioDraftV1");
    assert_eq!(
        manifest.system_template_sha256,
        "db1ca2a7a417968171771b334aa0fba4a6f942e373e199c8fff0bfb70edb4315"
    );
    assert_ne!(
        manifest.system_template_sha256,
        legacy.system_template_sha256
    );
    assert_eq!(
        validate_prompt_manifest(&manifest).unwrap(),
        PromptRole::RuntimeQaScenarioSynthesizer
    );

    let v3 = render(&base(
        PromptRole::RuntimeQaScenarioSynthesizerV3,
        RolePayloadV1::QaScenarioSynthesis {
            immutable_request_json: "{}".into(),
        },
    ))
    .unwrap()
    .manifest;
    assert_eq!(v3.role_version, "runtime_qa_scenarios/v3");
    assert_eq!(v3.output_schema_version, "QaScenarioDraftV1");
    assert_ne!(v3.system_template_sha256, manifest.system_template_sha256);
    let v3_system = PromptRole::RuntimeQaScenarioSynthesizerV3.system();
    for guidance in [
        "observable aspect of the requested platform",
        "browser aspect for web requests",
        "browser_open",
        "negative paths",
        "not final acceptance",
        "test names alone are never proof",
        "fail closed",
    ] {
        assert!(
            v3_system.contains(guidance),
            "v3 guidance missing: {guidance}"
        );
    }
    assert_eq!(
        validate_prompt_manifest(&v3).unwrap(),
        PromptRole::RuntimeQaScenarioSynthesizerV3
    );
}
