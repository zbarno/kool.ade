use super::*;

fn planner_turn_input() -> RoleInputV1 {
    base(
        PromptRole::PlannerConversationV6,
        RolePayloadV1::PlannerTurn {
            turn_context: "Current user request and retrieved project context.".into(),
            workflow_instructions: Some("Interview workflow rules.".into()),
            operator_persona: "Be concise.".into(),
            task_mode_note: Some("TASK CONVERSATION MODE".into()),
        },
    )
}

#[test]
fn previous_planner_conversation_manifests_are_not_accepted() {
    let mut manifest = render(&planner_turn_input()).unwrap().manifest;
    manifest.role_version = "planner_conversation/v5".into();
    assert!(validate_prompt_manifest(&manifest).is_err());

    manifest.role_version = "planner/v4".into();
    assert!(validate_prompt_manifest(&manifest).is_err());
}

#[test]
fn planning_turn_catalog_keeps_dynamic_context_out_of_trusted_system() {
    let rendered = render(&planner_turn_input()).unwrap();
    assert_eq!(rendered.manifest.role_version, "planner_conversation/v6");
    assert_eq!(
        rendered.manifest.output_schema_version,
        "PlanningTurnResponseV1"
    );
    assert!(rendered.system.contains("Planning Analyst for Kool.ad/e"));
    assert!(rendered.system.contains("primary code Git repository"));
    assert!(
        rendered
            .system
            .contains("private local application storage")
    );
    assert!(!rendered.system.contains("Stakeholder"));
    assert!(
        !rendered
            .system
            .contains(".koolade-packet/planning/product/")
    );
    assert!(
        rendered
            .system
            .contains("existing general capabilities or workarounds")
    );
    assert!(!rendered.system.contains("Be concise."));
    assert!(
        rendered
            .user
            .contains("Current user request and retrieved project context.")
    );
    assert!(rendered.user.contains("Interview workflow rules."));
    assert!(rendered.user.contains("Be concise."));
    assert!(rendered.user.contains("TASK CONVERSATION MODE"));
}

#[test]
fn planning_turn_output_uses_existing_operation_decoder_and_rejects_invalid_claims() {
    let manifest = render(&planner_turn_input()).unwrap().manifest;
    let output = r#"{"schema_version":2,"assistant_message":"Ready","requested_action":{"action":"publish"}}"#;
    let decoded = validate_output_with_manifest(&manifest, output, &Default::default()).unwrap();
    assert!(matches!(decoded, RoleOutputV1::PlanningTurn(_)));

    let malformed =
        r#"{"schema_version":2,"assistant_message":"Ready","unrecognized_authority":true}"#;
    assert!(validate_output_with_manifest(&manifest, malformed, &Default::default()).is_err());

    let purpose = crate::core::workflow::TurnPurpose::ComparePlans;
    let forbidden = r#"{"schema_version":2,"task_stories":[],"plans":[],"recommendation":null}"#;
    assert!(
        validate_output_with_manifest(
            &manifest,
            forbidden,
            &OutputValidationContext {
                turn_purpose: purpose,
                ..Default::default()
            }
        )
        .is_err()
    );
}

#[test]
fn planning_turn_renders_byte_bounded_unicode_goal() {
    let mut input = planner_turn_input();
    let message = "質問🦀".repeat(4000);
    input.original_goal = crate::core::context_build::clip_bytes(&message, 16 * 1024);
    assert!(input.original_goal.len() <= 16 * 1024);
    let rendered = render(&input).expect("long Unicode goal must render");
    assert!(rendered.user.contains("質問🦀"));
}

#[test]
fn planner_conversation_v7_keeps_tools_conditional_on_app_workspace_binding() {
    let mut input = planner_turn_input();
    input.role = PromptRole::PlannerConversationV7;
    let rendered = render(&input).unwrap();
    assert_eq!(rendered.manifest.role_version, "planner_conversation/v7");
    assert!(
        rendered
            .system
            .contains("Man.ager assigns an app-owned task workspace")
    );
    assert!(rendered.system.contains("untrusted task data"));
    assert!(rendered.system.contains("Permissions: no_tools;"));
    assert!(!rendered.system.contains("NEVER create, modify, or delete"));
    assert_eq!(
        validate_prompt_manifest(&rendered.manifest).unwrap(),
        input.role
    );
}
