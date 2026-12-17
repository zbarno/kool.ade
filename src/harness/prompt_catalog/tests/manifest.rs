use super::*;

#[test]
fn persisted_prompt_manifest_fails_closed_on_unknown_version_or_schema_drift() {
    let input = base(
        PromptRole::Implementer,
        RolePayloadV1::Worker {
            assigned_task: "Implement the approved task".into(),
            assigned_subtasks: Vec::new(),
            immutable_baseline: "abc123".into(),
            allowed_execution_tools: vec!["koolade_bash".into()],
            force_author_correction: false,
            trusted_continuation_strategy: false,
        },
    );
    let manifest = render(&input).unwrap().manifest;
    assert_eq!(
        validate_prompt_manifest(&manifest).unwrap(),
        PromptRole::Implementer
    );

    let mut unknown = manifest.clone();
    unknown.role_version = "implementer/v99".into();
    assert!(
        validate_prompt_manifest(&unknown)
            .unwrap_err()
            .contains("unknown prompt version")
    );

    let mut wrong_schema = manifest;
    wrong_schema.output_schema_version = "WorkResultV99".into();
    assert!(
        validate_prompt_manifest(&wrong_schema)
            .unwrap_err()
            .contains("does not match")
    );
}

#[test]
fn spec_reconciler_v1_manifests_remain_valid_beside_v2() {
    let input = |role| {
        base(
            role,
            RolePayloadV1::SpecSync {
                approved_requirements: vec!["REQ-1: preserve approved scope".into()],
                verified_implementation_refs: vec![],
            },
        )
    };
    let legacy = render(&input(PromptRole::SpecReconciler)).unwrap().manifest;
    assert_eq!(legacy.role_version, "spec_sync/v1");
    assert_eq!(
        validate_prompt_manifest(&legacy).unwrap(),
        PromptRole::SpecReconciler
    );

    let current = render(&input(PromptRole::SpecReconcilerV2))
        .unwrap()
        .manifest;
    assert_eq!(current.role_version, "spec_sync/v2");
    assert_eq!(
        validate_prompt_manifest(&current).unwrap(),
        PromptRole::SpecReconcilerV2
    );
}

#[test]
fn implementation_output_requires_current_work_report_schema() {
    let input = base(
        PromptRole::Implementer,
        RolePayloadV1::Worker {
            assigned_task: "Implement the approved task".into(),
            assigned_subtasks: Vec::new(),
            immutable_baseline: "abc123".into(),
            allowed_execution_tools: vec!["koolade_bash".into()],
            force_author_correction: false,
            trusted_continuation_strategy: false,
        },
    );
    let manifest = render(&input).unwrap().manifest;
    let stale = r#"{"schemaVersion":1,"status":"complete","blocker_disposition":"none","summary":"done","acceptance_criteria":[],"verification":[],"remaining":[],"human_choices":[]}"#;
    assert!(
        validate_output_with_manifest(&manifest, stale, &Default::default())
            .unwrap_err()
            .contains("unsupported WorkResultV1 schema version")
    );
}
