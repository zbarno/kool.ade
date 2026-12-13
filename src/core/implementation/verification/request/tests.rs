use super::*;

#[test]
// Covers the evidence-manifest-to-prompt-render boundary: a manifest-only unit check cannot
// prove the request passes renderer validation. No external services; negligible setup cost.
fn approved_product_reference_is_a_distinct_item_in_the_rendered_worker_request() {
    use crate::harness::prompt_catalog::{PromptRole, RoleInputV1, RolePayloadV1, render};
    let evidence = evidence_manifest(
        "workspace-1",
        "Implement the approved task.".into(),
        Some("REQ-7: approved"),
    );
    assert_eq!(evidence.len(), 2);
    assert_ne!(evidence[0].id, evidence[1].id);
    let rendered = render(&RoleInputV1 {
        role: PromptRole::Implementer,
        workspace_uid: "workspace-1".into(),
        feature_uid: "00000000-0000-4000-8000-000000000001".into(),
        task_uid: Some("00000000-0000-4000-8000-000000000002".into()),
        original_goal: "Implement the approved task.".into(),
        approved_spec_ref: None,
        approved_spec_hash: None,
        decision_refs: Vec::new(),
        evidence_manifest: evidence,
        execution_policy_ref: "implementation/task-clone/v1".into(),
        output_schema_version: PromptRole::Implementer.output_schema_version().into(),
        payload: RolePayloadV1::Worker {
            assigned_task: "Implement the approved task.".into(),
            assigned_subtasks: Vec::new(),
            immutable_baseline: "0123456789abcdef".into(),
            allowed_execution_tools: vec!["koolade_bash".into()],
        },
    })
    .unwrap();
    assert!(rendered.user.contains("REQ-7: approved"));
}

struct Host;

impl crate::computer_use::mcp::ComputerUseMcpHostV1 for Host {
    fn handle(
        &self,
        _caller: &crate::computer_use::mcp::ComputerUseCallerV1,
        _request: crate::computer_use::mcp::ComputerUseMcpRequestV1,
        _cancelled: &std::sync::atomic::AtomicBool,
    ) -> crate::computer_use::mcp::ComputerUseMcpResponseV1 {
        crate::computer_use::mcp::ComputerUseMcpResponseV1 {
            schema_version: crate::computer_use::mcp::COMPUTER_USE_MCP_VERSION_V1,
            status: crate::computer_use::mcp::ComputerUseMcpStatusV1::Blocked,
            summary: "synthetic unavailable result".into(),
            reason_code: Some("test_unavailable".into()),
            session_id: None,
            capabilities: Vec::new(),
            observation: None,
            action_outcome: None,
        }
    }
}

fn context() -> crate::core::implementation::ComputerUseRunContext {
    crate::core::implementation::ComputerUseRunContext {
        project_id: "00000000-0000-4000-8000-000000000001".into(),
        user_id: "00000000-0000-4000-8000-000000000003".into(),
        session_id: "00000000-0000-4000-8000-000000000004".into(),
        host: std::sync::Arc::new(Host),
    }
}

#[test]
fn implementation_access_is_app_bound_to_task_and_exact_role() {
    let context = context();
    let implementer = access_for_role(
        &context,
        Some("00000000-0000-4000-8000-000000000002"),
        crate::harness::prompt_catalog::PromptRole::Implementer,
    )
    .unwrap();
    assert_eq!(implementer.caller.identity.project_id, context.project_id);
    assert_eq!(
        implementer.caller.identity.task_id,
        "00000000-0000-4000-8000-000000000002"
    );
    assert_eq!(implementer.caller.identity.user_id, context.user_id);
    assert_eq!(implementer.caller.identity.session_id, context.session_id);
    assert_eq!(implementer.caller.role_id, "implementer/v1");

    let repair = access_for_role(
        &context,
        Some("00000000-0000-4000-8000-000000000002"),
        crate::harness::prompt_catalog::PromptRole::RepairWorker,
    )
    .unwrap();
    assert_eq!(repair.caller.role_id, "repair/v1");
}

#[test]
fn non_worker_roles_and_invalid_task_ids_receive_no_computer_use_access() {
    let context = context();
    assert!(
        access_for_role(
            &context,
            Some("00000000-0000-4000-8000-000000000002"),
            crate::harness::prompt_catalog::PromptRole::Planner,
        )
        .is_none()
    );
    assert!(
        access_for_role(
            &context,
            None,
            crate::harness::prompt_catalog::PromptRole::Implementer,
        )
        .is_none()
    );
    assert!(
        access_for_role(
            &context,
            Some("ticket-path-not-a-task-uuid"),
            crate::harness::prompt_catalog::PromptRole::Implementer,
        )
        .is_none()
    );
}
