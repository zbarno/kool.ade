use super::*;

#[path = "persisted/changed_source.rs"]
mod changed_source;

fn persist_outcome(
    session: &ExecutionSession,
    command: &str,
    stdout: &str,
    request_sequence: u64,
    succeeded: bool,
) -> ExecutionOutput {
    use crate::persistence::execution_records::{
        DockerResourceUsageV1, ExecutionPhaseTimingsV1, ExecutionRecordV1,
    };

    let request = session.retryguard_test_request(command, request_sequence);
    let mut result = result();
    result.execution_id.clone_from(&request.execution_id);
    result.exit_code = Some(if succeeded { 0 } else { 101 });
    result.phase_timings.cleanup_ms = Some(1);
    let started_at_unix_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    let ended_at_unix_ms = started_at_unix_ms + 1;
    let record = ExecutionRecordV1 {
        schema_version: 1,
        execution_id: request.execution_id.clone(),
        request: Some(request.clone()),
        project_id: request.project_id.clone(),
        task_id: request.task_id.clone(),
        target_id: request.target.target_id.clone(),
        controller_target_id: None,
        owner_instance_id: crate::persistence::execution_records::owner_instance_id().unwrap(),
        container_name: None,
        workspace_lease_id: None,
        workspace_source_sha: request.workspace.source_sha.clone(),
        destination_sha: request.destination_sha.clone(),
        workspace_manifest: Some(vec![
            directory("src"),
            directory("src/app"),
            entry(
                "src/app.rs",
                Some(if request_sequence <= 2 { 'a' } else { 'c' }),
            ),
            directory("src/app/root"),
            entry("src/app/root/self_improvement_test_support.rs", Some('b')),
        ]),
        container_id: None,
        command_id: None,
        command_started: true,
        result: Some(result.clone()),
        image_digest: request.image_digest.clone(),
        policy_version: "docker-policy-v1".into(),
        lease_generation: request.cancellation_generation,
        lease_expires_at_unix_ms: Some(started_at_unix_ms + 60_000),
        attempt: request_sequence as u32,
        state: if succeeded {
            ExecutionRecordStateV1::Succeeded
        } else {
            ExecutionRecordStateV1::Failed
        },
        event_cursor: 0,
        output_bytes: stdout.len() as u64,
        started_at_unix_ms,
        updated_at_unix_ms: ended_at_unix_ms,
        ended_at_unix_ms: Some(ended_at_unix_ms),
        exit_code: result.exit_code,
        artifacts: Vec::new(),
        docker_usage: DockerResourceUsageV1::default(),
        phase_timings: ExecutionPhaseTimingsV1::default(),
        cleanup: ExecutionCleanupStateV1::Complete,
    };
    assert!(record.validate().is_ok());
    crate::persistence::execution_records::save(&record).unwrap();
    ExecutionOutput {
        stdout: stdout.into(),
        stderr: String::new(),
        result,
    }
}

#[test]
fn persisted_failure_outcome_uses_validated_manifest_and_ignores_test_support_edits() {
    let session = crate::execution::session::telemetry_test_session();
    let workspace = session.workspace();
    let binding = crate::harness::execution_security::session_bridge::SessionBinding {
        session_id: uuid::Uuid::new_v4().hyphenated().to_string(),
        capability_id: uuid::Uuid::new_v4().hyphenated().to_string(),
        task_id: workspace.task_id.clone(),
        workspace_id: format!(
            "{}:{}:{}",
            workspace.project_id, workspace.task_id, workspace.source_sha
        ),
        access: "implementation".into(),
        target_id: "local".into(),
        target_arch: Some("x86_64".into()),
    };
    let command = "cargo test --locked --offline --lib parser::accepts_header";
    let output = persist_outcome(
        &session,
        command,
        "test parser::accepts_header ... FAILED",
        1,
        false,
    );

    let verified = load_verified_outcome(&session, &binding, command, &output, false)
        .expect("persisted failed command and validated source manifest establish evidence");
    assert_eq!(verified.request_sequence, 1);
    assert_eq!(verified.session_id, binding.session_id);
    let test_support_only_change = vec![
        directory("src"),
        directory("src/app"),
        entry("src/app.rs", Some('a')),
        directory("src/app/root"),
        entry("src/app/root/self_improvement_test_support.rs", Some('c')),
    ];
    assert_eq!(
        verified.source_digest,
        source_digest(&test_support_only_change).unwrap()
    );

    let inline_test_only_edit = vec![
        directory("src"),
        directory("src/app"),
        entry("src/app.rs", Some('c')),
    ];
    assert_ne!(
        verified.source_digest,
        source_digest(&inline_test_only_edit).unwrap(),
        "file hashes cannot distinguish inline cfg(test) edits from production source edits"
    );
}

#[test]
fn production_preflight_remembers_strategy_after_zero_test_outcome() {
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

    let command = "cargo test --locked --offline --lib parser::accepts_header";
    for sequence in [1, 2] {
        let failed = persist_outcome(
            &session,
            command,
            "test parser::accepts_header ... FAILED",
            sequence,
            false,
        );
        let verified = load_verified_outcome(&session, &binding, command, &failed, false).unwrap();
        crate::harness::execution_security::record_implementation_failed_focused_test_with_source(
            &buffer,
            command,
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

    let strategy = "inspect the boundary and select representative parser cases";
    let mut request = crate::harness::execution_security::session_bridge::ToolRequest {
        session_id: binding.session_id.clone(),
        capability_id: binding.capability_id.clone(),
        task_id: binding.task_id.clone(),
        workspace_id: binding.workspace_id.clone(),
        access: binding.access.clone(),
        command: command.into(),
        timeout_seconds: 30,
        diagnostic_strategy: Some(strategy.into()),
    };
    assert!(
        super::super::super::check_handoff::preflight_tool_request(
            &request,
            &binding,
            Some(&buffer)
        )
        .unwrap()
        .is_none()
    );

    let zero_tests = ExecutionOutput {
        stdout: "test result: ok. 0 passed; 0 failed".into(),
        stderr: String::new(),
        result: {
            let mut result = result();
            result.execution_id = "44444444-4444-4444-8444-444444444444".into();
            result
        },
    };
    super::super::super::check_handoff::record_check_outcome(
        &buffer,
        command,
        &zero_tests,
        crate::harness::execution_security::implementation_diagnostic_strategy_digest(Some(
            strategy,
        )),
        None,
    );
    request.diagnostic_strategy = Some(strategy.into());
    let blocked = super::super::super::check_handoff::preflight_tool_request(
        &request,
        &binding,
        Some(&buffer),
    )
    .unwrap()
    .expect("same accepted strategy must remain deferred after zero named tests");
    assert!(blocked.is_error);
}
