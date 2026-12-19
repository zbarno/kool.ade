use super::*;

#[test]
fn persisted_changed_source_check_arms_only_one_focused_retry() {
    let session = crate::execution::session::telemetry_test_session();
    let workspace = session.workspace();
    let workspace_id = format!(
        "{}:{}:{}",
        workspace.project_id, workspace.task_id, workspace.source_sha
    );
    let _guard =
        crate::harness::execution_security::ImplementationCheckHandoff::begin(&workspace_id);
    let buffer = crate::harness::execution_security::ImplementationCheckHandoff::bridge_buffer(
        &workspace_id,
    )
    .unwrap();
    let binding = crate::harness::execution_security::session_bridge::SessionBinding {
        session_id: uuid::Uuid::new_v4().hyphenated().to_string(),
        capability_id: uuid::Uuid::new_v4().hyphenated().to_string(),
        task_id: workspace.task_id.clone(),
        workspace_id,
        access: "implementation".into(),
        target_id: "local".into(),
        target_arch: Some("x86_64".into()),
    };
    crate::harness::execution_security::activate_implementation_retry_session(
        &buffer,
        &binding.session_id,
    );
    let focused = "cargo test --locked --offline --lib parser::accepts_header";
    for sequence in [1, 2] {
        let failed = persist_outcome(
            &session,
            focused,
            "test parser::accepts_header ... FAILED",
            sequence,
            false,
        );
        let verified = load_verified_outcome(&session, &binding, focused, &failed, false).unwrap();
        crate::harness::execution_security::record_implementation_failed_focused_test_with_source(
            &buffer,
            focused,
            &failed.stdout,
            &failed.stderr,
            crate::harness::execution_security::ImplementationFailureEvidence::validated(
                None,
                verified.source_digest,
                verified.request_sequence,
                &verified.session_id,
            ),
        );
    }

    let check = "cargo check --locked --offline --tests";
    let successful = persist_outcome(&session, check, "Finished dev profile", 3, true);
    let verified = load_verified_outcome(&session, &binding, check, &successful, true)
        .expect("successful check must match its persisted execution record");
    assert_eq!(verified.request_sequence, 3);
    assert!(
        super::super::super::super::check_handoff::record_check_outcome_for_session(
            &buffer,
            check,
            &successful,
            None,
            Some(&verified),
            &binding.session_id,
        )
        .is_none()
    );

    let request = crate::harness::execution_security::session_bridge::ToolRequest {
        session_id: binding.session_id.clone(),
        capability_id: binding.capability_id.clone(),
        task_id: binding.task_id.clone(),
        workspace_id: binding.workspace_id.clone(),
        access: binding.access.clone(),
        command: focused.into(),
        timeout_seconds: 30,
        diagnostic_strategy: None,
    };
    assert!(
        super::super::super::super::check_handoff::preflight_tool_request(
            &request,
            &binding,
            Some(&buffer),
        )
        .unwrap()
        .is_none()
    );
    assert!(
        super::super::super::super::check_handoff::preflight_tool_request(
            &request,
            &binding,
            Some(&buffer),
        )
        .unwrap()
        .is_some_and(|response| response.is_error)
    );
}
