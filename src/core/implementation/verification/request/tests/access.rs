use super::*;

#[test]
fn first_manager_assigned_repair_uses_the_authorized_repair_role() {
    use crate::harness::prompt_catalog::PromptRole;

    assert_eq!(repair_worker_role(true, 0, 1), PromptRole::RepairWorker);
    assert_eq!(repair_worker_role(false, 0, 1), PromptRole::Implementer);
    assert_eq!(repair_worker_role(false, 1, 1), PromptRole::RepairWorker);

    let context = context();
    let access = access_for_role(
        &context,
        Some("00000000-0000-4000-8000-000000000002"),
        repair_worker_role(true, 0, 1),
    )
    .unwrap();
    assert_eq!(access.caller.role_id, "repair/v1");
}

#[test]
fn manager_repair_assignment_is_validated_and_typed_with_exact_scope() {
    let repair = crate::core::implementation::ManagerRepairContextV1 {
        work_id: "00000000-0000-4000-8000-000000000001".into(),
        task_uid: "00000000-0000-4000-8000-000000000002".into(),
        finding_id: "review-finding-7".into(),
        finding_fingerprint: Some("a".repeat(64)),
        reviewed_subject_hash: "b".repeat(64),
        reviewed_head_sha: "c".repeat(40),
        evidence_ref: "code-review-finding:0123456789abcdef01234567".into(),
        manager_reason: "This blocks the approved task behavior.".into(),
        finding_record: "Required validation is missing.".into(),
    };

    let assignment = manager_repair_assignment(&repair, Some(&repair.task_uid), true).unwrap();
    assert!(assignment.contains(&repair.work_id));
    assert!(assignment.contains(&repair.finding_id));
    assert!(assignment.contains(&repair.reviewed_head_sha));
    assert!(
        manager_repair_assignment(&repair, Some("00000000-0000-4000-8000-000000000003"), true)
            .is_err()
    );

    let mut invalid = repair;
    invalid.reviewed_head_sha = "not-a-head".into();
    assert!(manager_repair_assignment(&invalid, Some(&invalid.task_uid), true).is_err());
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
