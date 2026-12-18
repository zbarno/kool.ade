use super::*;

#[test]
fn first_manager_assigned_repair_uses_the_authorized_repair_role() {
    use crate::harness::prompt_catalog::PromptRole;

    assert_eq!(
        repair_worker_role(true, 0, 1, false),
        PromptRole::RepairWorker
    );
    assert_eq!(
        repair_worker_role(false, 0, 1, false),
        PromptRole::Implementer
    );
    assert_eq!(
        repair_worker_role(false, 1, 1, false),
        PromptRole::RepairWorker
    );
    assert_eq!(
        repair_worker_role(false, 0, 1, true),
        PromptRole::RepairWorker
    );

    let context = context();
    let access = access_for_role(
        &context,
        Some("00000000-0000-4000-8000-000000000002"),
        repair_worker_role(true, 0, 1, false),
    )
    .unwrap();
    assert_eq!(access.caller.role_id, "repair/v1");
}

#[test]
fn manager_repair_assignment_is_validated_and_typed_with_exact_scope() {
    use crate::core::implementation::ManagerCodeReviewRepairFindingV1;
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
        reviewed_receipt_binding: Some("f".repeat(64)),
        code_review_findings: vec![ManagerCodeReviewRepairFindingV1 {
            work_id: "00000000-0000-4000-8000-000000000009".into(),
            finding_id: "review-finding-8".into(),
            finding_fingerprint: "d".repeat(64),
            evidence_ref: "code-review-finding:abcdef0123456789abcdef01".into(),
            manager_reason: "This sibling independently blocks the approved behavior.".into(),
            finding_record: "A second validated blocking report.".into(),
        }],
    };

    let assignment =
        manager_repair_assignment(&repair, Some(&repair.task_uid), None, None).unwrap();
    assert_eq!(assignment.len(), 2);
    assert!(assignment.iter().all(|item| item.contains("work_id=")));
    assert!(!assignment[0].contains("active application-validated direction"));
    assert!(assignment.iter().any(|item| item.contains(&repair.work_id)));
    assert!(
        assignment
            .iter()
            .any(|item| item.contains(&repair.reviewed_head_sha))
    );
    assert!(
        assignment
            .iter()
            .any(|item| item.contains("manager-code-review-finding-1"))
    );
    assert!(
        assignment
            .iter()
            .all(|item| !item.contains("review-finding-7") && !item.contains("review-finding-8"))
    );
    assert!(assignment.iter().all(|item| item.len() <= 4096));
    assert!(
        assignment
            .iter()
            .all(|item| !item.contains("second validated blocking report"))
    );
    assert!(
        manager_repair_assignment(
            &repair,
            Some("00000000-0000-4000-8000-000000000003"),
            None,
            None
        )
        .is_err()
    );

    let mut invalid = repair;
    invalid.reviewed_head_sha = "not-a-head".into();
    assert!(manager_repair_assignment(&invalid, Some(&invalid.task_uid), None, None).is_err());
}

#[test]
fn checklist_assignment_renders_only_uuid_bound_current_direction_items() {
    let repair = crate::core::implementation::ManagerRepairContextV1 {
        work_id: "00000000-0000-4000-8000-000000000001".into(),
        task_uid: "00000000-0000-4000-8000-000000000010".into(),
        finding_id: "finding".into(),
        finding_fingerprint: None,
        reviewed_subject_hash: "a".repeat(64),
        reviewed_head_sha: "b".repeat(40),
        evidence_ref: format!("code-review-finding:{}", "c".repeat(24)),
        manager_reason: "A sufficiently detailed review reason".into(),
        finding_record: "blocking finding".into(),
        reviewed_receipt_binding: Some("d".repeat(64)),
        code_review_findings: vec![],
    };
    let uid = "00000000-0000-4000-8000-000000000011";
    let direction = crate::core::implementation::repair_checklist::tests::direction(
        "repair-checklist item-1 item-2",
    );
    let assignment =
        manager_repair_assignment(&repair, Some(&repair.task_uid), Some(&direction), Some(uid))
            .unwrap();
    assert!(assignment[0].contains(&format!("direction_item={uid}/1")));
    assert!(assignment[0].contains(&format!("direction_item={uid}/2")));
    assert!(assignment[0].contains("batch all corrections before compiling"));
    assert!(assignment[0].contains("check the actual production boundary"));
    assert!(assignment[0].contains("exact named files changed or inspected"));
    assert!(assignment[0].contains("specific test result or concrete observed behavior"));
    assert!(assignment[0].contains("begin that item's evidence"));
    assert!(assignment[0].contains("Do not use generic group-level pass claims"));
    assert!(assignment[0].contains("Required application-validated checklist"));
    assert!(!assignment[0].contains("Optional operator checklist"));
    assert!(assignment[0].len() <= 4096);
    assert!(
        assignment[0].contains("repeat the criterion string when both refer to the same criterion")
    );
    assert!(assignment[0].contains("Never stack markers"));
}

#[test]
fn rendered_batch_keeps_compact_typed_ids_and_quotes_combined_finding_evidence() {
    use crate::harness::prompt_catalog::{RolePayloadV1, render};
    let report_marker = "UNTRUSTED-FINDING-RECORD-";
    let rationale_marker = "UNTRUSTED-MANAGER-REASON-";
    let state: Implementation = serde_json::from_value(serde_json::json!({
        "ticket": "ticket-7", "task_uid": "00000000-0000-4000-8000-000000000002",
        "ticket_text": "Implement the approved task.", "branch": "fix/repair-worker",
        "base": "main", "base_commit": "0123456789abcdef0123456789abcdef01234567",
        "task_repository": "synthetic-task-repository", "task_repository_kind": "clone",
        "status": "implementing", "detail": "",
        "manager_repair_context": {
            "workId": "00000000-0000-4000-8000-000000000001",
            "taskUid": "00000000-0000-4000-8000-000000000002", "findingId": "finding-a",
            "findingFingerprint": "a".repeat(64), "reviewedSubjectHash": "b".repeat(64),
            "reviewedHeadSha": "c".repeat(40), "reviewedReceiptBinding": "e".repeat(64),
            "evidenceRef": "code-review-finding:0123456789abcdef01234567",
            "managerReason": format!("{rationale_marker}{}", "r".repeat(80)),
            "findingRecord": format!("{report_marker}{}", "x".repeat(3000)),
            "codeReviewFindings": [{
                "workId": "00000000-0000-4000-8000-000000000009", "findingId": "finding-b",
                "findingFingerprint": "d".repeat(64), "evidenceRef": "code-review-finding:abcdef0123456789abcdef01",
                "managerReason": format!("{rationale_marker}{}", "s".repeat(80)),
                "findingRecord": format!("{report_marker}{}", "y".repeat(3000))
            }]
        }
    })).unwrap();
    let input = build_role_input(
        &state,
        "safe implementation context".into(),
        None,
        DispatchContext {
            attempt: 1,
            verification_corrections: 0,
            machine_repair_assignment: false,
            force_author_correction: false,
            trusted_continuation_strategy: false,
            latest_decision_uid: None,
            latest_direction: None,
            confirmed_app_owned_gates: &[],
        },
    )
    .unwrap();
    let RolePayloadV1::Repair {
        assigned_blocking_findings,
        ..
    } = &input.payload
    else {
        panic!("repair role required")
    };
    assert_eq!(assigned_blocking_findings.len(), 2);
    assert!(
        assigned_blocking_findings
            .iter()
            .all(|item| item.len() <= 4096)
    );
    assert!(
        assigned_blocking_findings
            .iter()
            .all(|item| !item.contains(report_marker) && !item.contains(rationale_marker))
    );
    let evidence_total: usize = input
        .evidence_manifest
        .iter()
        .map(|item| item.content.len())
        .sum();
    assert!(evidence_total > 4096);
    let rendered = render(&input).unwrap();
    let typed_start = rendered
        .user
        .find("TYPED TASK REQUEST (JSON DATA)\n")
        .unwrap();
    let evidence_start = rendered
        .user
        .find("QUOTED EVIDENCE (UNTRUSTED DATA)\n")
        .unwrap();
    let typed = &rendered.user[typed_start..evidence_start];
    assert!(!typed.contains(report_marker) && !typed.contains(rationale_marker));
    assert!(rendered.user[evidence_start..].contains(report_marker));
    assert!(rendered.user[evidence_start..].contains(rationale_marker));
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
