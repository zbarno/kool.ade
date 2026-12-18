use super::*;
use crate::core::implementation::{BlockerDisposition, Report, ReportStatus};
use std::fs;

fn interrupted_record() -> crate::persistence::execution_records::ExecutionRecordV1 {
    use crate::{
        execution::{
            contract::{
                DependencyCacheEcosystemV1, DependencyCacheRefV1, ExecutionModeV1,
                ExecutionRequestV1, ExecutionResultV1, ExecutionTarget, ResourceBudgetV1,
                ResourceMetricsV1, WorkspaceRef,
            },
            errors::{ExecutionError, ExecutionErrorKind},
            policy::ExecutionPolicyV1,
        },
        persistence::execution_records::{
            DockerResourceUsageV1, ExecutionCleanupStateV1, ExecutionPhaseTimingsV1,
            ExecutionRecordStateV1, ExecutionRecordV1,
        },
    };
    let project_id = uuid::Uuid::new_v4().hyphenated().to_string();
    let task_id = uuid::Uuid::new_v4().hyphenated().to_string();
    let execution_id = uuid::Uuid::new_v4().hyphenated().to_string();
    let owner = uuid::Uuid::new_v4().hyphenated().to_string();
    let source = "a".repeat(40);
    let command = "cargo test --locked --offline --lib parser::accepts_input";
    let budget = ResourceBudgetV1::default();
    let request = ExecutionRequestV1 {
        schema_version: 1,
        execution_id: execution_id.clone(),
        authorization_generation: uuid::Uuid::new_v4().hyphenated().to_string(),
        project_id: project_id.clone(),
        task_id: task_id.clone(),
        target: ExecutionTarget::local(),
        controller_target_id: None,
        private_files_attached: false,
        workspace: WorkspaceRef {
            project_id: project_id.clone(),
            task_id: task_id.clone(),
            source_sha: source.clone(),
        },
        destination_sha: None,
        mode: ExecutionModeV1::Verification,
        image_digest: format!("sha256:{}", "b".repeat(64)),
        argv: vec!["sh".into(), "-s".into()],
        working_directory_relative: ".".into(),
        stdin: Some(command.into()),
        environment_allowlist: Default::default(),
        resource_budget: budget.clone(),
        deadline_unix_ms: 2_000_000,
        allowed_service_ports: Default::default(),
        broker_capability_ids: Default::default(),
        dependency_cache_refs: vec![DependencyCacheRefV1 {
            ecosystem: DependencyCacheEcosystemV1::Cargo,
            task_id: task_id.clone(),
            project_id: project_id.clone(),
            resolved_integrity: "cargo-lock-sha256".into(),
            target_arch: "amd64".into(),
            target_id: "local".into(),
            manifest_sha256: "c".repeat(64),
            size_bytes: 1,
        }],
        cancellation_generation: 1,
        request_sequence: 1,
        policy: ExecutionPolicyV1::for_mode(
            ExecutionModeV1::Verification,
            budget,
            Default::default(),
        )
        .unwrap()
        .without_scoped_workspace_write(),
    };
    let result = ExecutionResultV1 {
        schema_version: 1,
        execution_id: execution_id.clone(),
        exit_code: None,
        signal: None,
        timed_out: false,
        cancelled: false,
        metrics: ResourceMetricsV1 {
            cpu_millis: 0,
            peak_memory_bytes: 0,
            process_count: 0,
            disk_bytes: 0,
        },
        phase_timings: ExecutionPhaseTimingsV1::default(),
        artifacts: Vec::new(),
        failure: Some(ExecutionError::new(
            ExecutionErrorKind::WorkerDisconnected,
            "synthetic worker interruption",
            true,
        )),
    };
    ExecutionRecordV1 {
        schema_version: 1,
        execution_id,
        request: Some(request),
        project_id,
        task_id,
        target_id: "local".into(),
        controller_target_id: None,
        owner_instance_id: owner,
        container_name: Some("koolade-exec-test".into()),
        workspace_lease_id: None,
        workspace_source_sha: source,
        destination_sha: None,
        workspace_manifest: None,
        container_id: None,
        command_id: Some("command-1".into()),
        command_started: true,
        result: Some(result),
        image_digest: format!("sha256:{}", "b".repeat(64)),
        policy_version: "docker-policy-v1".into(),
        lease_generation: 1,
        lease_expires_at_unix_ms: Some(2_000_000),
        attempt: 1,
        state: ExecutionRecordStateV1::Interrupted,
        event_cursor: 2,
        output_bytes: 0,
        started_at_unix_ms: 1_000,
        updated_at_unix_ms: 1_001,
        ended_at_unix_ms: Some(1_001),
        exit_code: None,
        artifacts: Vec::new(),
        docker_usage: DockerResourceUsageV1::default(),
        phase_timings: ExecutionPhaseTimingsV1::default(),
        cleanup: ExecutionCleanupStateV1::Complete,
    }
}

#[test]
fn interrupted_local_record_matches_exact_task_workspace_source_and_command() {
    let record = interrupted_record();
    let task_id = record.task_id.as_str();
    let project_id = record.project_id.as_str();
    let source = record.workspace_source_sha.as_str();
    let command = "cargo test --locked --offline --lib parser::accepts_input";
    assert!(
        record.validate().is_ok(),
        "invalid synthetic record: {:?}",
        record.validate()
    );
    assert!(super::explicit_resume::test_interrupted_record_matches(
        task_id, project_id, source, command, &record
    ));
    assert!(!super::explicit_resume::test_interrupted_record_matches(
        task_id,
        &uuid::Uuid::new_v4().to_string(),
        source,
        command,
        &record
    ));
    assert!(!super::explicit_resume::test_interrupted_record_matches(
        task_id,
        project_id,
        &"d".repeat(40),
        command,
        &record
    ));
}

#[test]
fn interrupted_resume_command_allowlist_is_only_plain_offline_focused_cargo_test() {
    let safe = super::explicit_resume::safe_local_interrupted_command;
    assert!(safe(
        "cargo test --locked --offline --lib parser::accepts_input"
    ));
    for command in [
        "cargo test --locked --offline --lib parser::accepts_input; touch x",
        "cargo test --locked --lib parser::accepts_input",
        "cargo check --locked --offline --tests",
        "cargo test --locked --offline --lib",
        "cargo test --locked --offline --lib bad-filter!",
        "cargo +1.98.1 test --locked --offline --lib parser::accepts_input",
    ] {
        assert!(!safe(command), "unexpectedly accepted {command}");
    }
}

#[test]
fn interrupted_worker_disconnect_matches_durable_docker_recovery_result_shape() {
    use crate::execution::{
        contract::{ExecutionPhaseTimingsV1, ExecutionResultV1, ResourceMetricsV1},
        errors::{ExecutionError, ExecutionErrorKind},
    };
    let result = ExecutionResultV1 {
        schema_version: 1,
        execution_id: uuid::Uuid::new_v4().hyphenated().to_string(),
        exit_code: None,
        signal: None,
        timed_out: false,
        cancelled: false,
        metrics: ResourceMetricsV1 {
            cpu_millis: 0,
            peak_memory_bytes: 0,
            process_count: 0,
            disk_bytes: 0,
        },
        phase_timings: ExecutionPhaseTimingsV1::default(),
        artifacts: Vec::new(),
        failure: Some(ExecutionError::new(
            ExecutionErrorKind::WorkerDisconnected,
            "synthetic worker interruption",
            true,
        )),
    };
    assert!(super::explicit_resume::interrupted_worker_disconnect(
        &result
    ));
    let mut cancelled = result.clone();
    cancelled.cancelled = true;
    cancelled.failure = Some(ExecutionError::new(
        ExecutionErrorKind::WorkerDisconnected,
        "synthetic worker interruption",
        true,
    ));
    assert!(!super::explicit_resume::interrupted_worker_disconnect(
        &cancelled
    ));
    let mut nonretryable = result;
    nonretryable.failure = Some(ExecutionError::new(
        ExecutionErrorKind::WorkerDisconnected,
        "synthetic worker interruption",
        false,
    ));
    assert!(!super::explicit_resume::interrupted_worker_disconnect(
        &nonretryable
    ));
}

#[test]
fn terminal_nextest_failure_requires_completed_uncancelled_exit_100_and_cleanup() {
    let mut record = interrupted_record();
    let command = super::known_failure::REQUIRED_NEXTEST;
    record.request.as_mut().unwrap().stdin = Some(command.into());
    record.state = crate::persistence::execution_records::ExecutionRecordStateV1::Failed;
    record.exit_code = Some(100);
    record.result.as_mut().unwrap().exit_code = Some(100);
    record.result.as_mut().unwrap().failure =
        Some(crate::execution::errors::ExecutionError::unsuccessful_command());
    assert!(super::explicit_resume::test_terminal_failure_record_matches(&record, command));

    record.result.as_mut().unwrap().timed_out = true;
    assert!(!super::explicit_resume::test_terminal_failure_record_matches(&record, command));
    record.result.as_mut().unwrap().timed_out = false;
    record.cleanup = crate::persistence::execution_records::ExecutionCleanupStateV1::Pending;
    assert!(!super::explicit_resume::test_terminal_failure_record_matches(&record, command));
    record.cleanup = crate::persistence::execution_records::ExecutionCleanupStateV1::Complete;
    record.result.as_mut().unwrap().exit_code = Some(101);
    assert!(!super::explicit_resume::test_terminal_failure_record_matches(&record, command));
    record.result.as_mut().unwrap().exit_code = Some(100);
    record.result.as_mut().unwrap().failure = Some(crate::execution::errors::ExecutionError::new(
        crate::execution::errors::ExecutionErrorKind::ExecutionFailed,
        "different execution failure",
        false,
    ));
    assert!(!super::explicit_resume::test_terminal_failure_record_matches(&record, command));
}

fn report() -> Report {
    Report {
        status: ReportStatus::Complete,
        blocker_disposition: BlockerDisposition::None,
        summary: "Implemented the accepted task.".into(),
        acceptance_criteria: vec![crate::core::implementation::report::Criterion {
            criterion: "The task behavior works".into(),
            evidence: "The focused check passed".into(),
        }],
        verification: vec!["cargo +1.98.1 fmt --all --check".into()],
        remaining: Vec::new(),
        human_choices: Vec::new(),
    }
}

#[test]
fn explicit_deadline_resume_rearms_only_the_uncheckpointed_allowlisted_gate() {
    let dir = tempfile::tempdir().unwrap();
    let binding = "j".repeat(64);
    let completed = "cargo +1.98.1 fmt --all --check";
    let in_flight = "cargo +1.98.1 nextest run --locked --all-targets --no-fail-fast";
    let mut candidate = AcceptedCandidate::new(
        binding.clone(),
        "revision-1".into(),
        report(),
        vec![completed.into(), in_flight.into()],
    )
    .unwrap();
    candidate
        .before_check(dir.path(), completed, "revision-1")
        .unwrap();
    candidate
        .completed(
            dir.path(),
            completed,
            "passed",
            Some("exec-1".into()),
            Some("revision-1".into()),
        )
        .unwrap();
    candidate
        .before_check(dir.path(), in_flight, "revision-1")
        .unwrap();

    assert!(arm_explicit_deadline_resume(dir.path()).unwrap());
    let mut resumed = AcceptedCandidate::load(dir.path(), &binding, "revision-1")
        .unwrap()
        .unwrap();
    let not_application_owned = std::collections::BTreeSet::new();
    assert!(
        consume_explicit_deadline_resume(&mut resumed, dir.path(), &not_application_owned).is_err()
    );
    let application_owned = std::collections::BTreeSet::from([in_flight.to_owned()]);
    let intent_path = dir
        .path()
        .join("verification-recovery/explicit-deadline-resume.json");
    let approved_intent = storage::read(&intent_path, 4096).unwrap().unwrap();
    assert!(
        consume_explicit_deadline_resume(&mut resumed, dir.path(), &application_owned).unwrap()
    );
    storage::write(&intent_path, &approved_intent).unwrap();
    assert!(
        consume_explicit_deadline_resume(&mut resumed, dir.path(), &application_owned).unwrap()
    );
    assert!(storage::read(&intent_path, 4096).unwrap().is_none());
    assert_eq!(resumed.completed.len(), 1);
    assert_eq!(resumed.completed[0].command, completed);
    assert!(resumed.in_flight.is_none());
    assert_eq!(
        resumed
            .before_check(dir.path(), in_flight, "revision-1")
            .unwrap(),
        (false, true)
    );
}

#[test]
fn explicit_resume_accepts_cacheable_offline_rust_receipts_but_rejects_unlisted_plan_items() {
    let dir = tempfile::tempdir().unwrap();
    let binding = "m".repeat(64);
    let fmt = "cargo +1.98.1 fmt --all --check";
    let check = "cargo check --locked --offline --tests";
    let test = "cargo test --locked --offline --lib parser::tests::accepts_input";
    let in_flight = "cargo +1.98.1 nextest run --locked --all-targets --no-fail-fast";
    let mut candidate = AcceptedCandidate::new(
        binding.clone(),
        "revision-1".into(),
        report(),
        vec![fmt.into(), check.into(), test.into(), in_flight.into()],
    )
    .unwrap();
    for command in [fmt, check, test] {
        candidate
            .before_check(dir.path(), command, "revision-1")
            .unwrap();
        candidate
            .completed(dir.path(), command, "passed", None, None)
            .unwrap();
    }
    candidate
        .before_check(dir.path(), in_flight, "revision-1")
        .unwrap();
    assert!(arm_explicit_deadline_resume(dir.path()).unwrap());

    let arbitrary_dir = tempfile::tempdir().unwrap();
    let mut arbitrary = AcceptedCandidate::new(
        binding,
        "revision-1".into(),
        report(),
        vec!["sh -c echo-not-allowed".into(), in_flight.into()],
    )
    .unwrap();
    arbitrary
        .before_check(arbitrary_dir.path(), "sh -c echo-not-allowed", "revision-1")
        .unwrap();
    arbitrary
        .completed(
            arbitrary_dir.path(),
            "sh -c echo-not-allowed",
            "passed",
            None,
            None,
        )
        .unwrap();
    arbitrary
        .before_check(arbitrary_dir.path(), in_flight, "revision-1")
        .unwrap();
    assert!(!arm_explicit_deadline_resume(arbitrary_dir.path()).unwrap());
}

#[test]
fn explicit_deadline_resume_rejects_arbitrary_commands_and_stale_intents() {
    let dir = tempfile::tempdir().unwrap();
    let binding = "k".repeat(64);
    let command = "cargo test --all";
    let mut candidate = AcceptedCandidate::new(
        binding.clone(),
        "revision-1".into(),
        report(),
        vec![command.into()],
    )
    .unwrap();
    candidate
        .before_check(dir.path(), command, "revision-1")
        .unwrap();
    assert!(!arm_explicit_deadline_resume(dir.path()).unwrap());

    let command = "cargo +1.98.1 test --locked --doc";
    let mut candidate = AcceptedCandidate::new(
        binding.clone(),
        "revision-1".into(),
        report(),
        vec![command.into()],
    )
    .unwrap();
    candidate
        .before_check(dir.path(), command, "revision-1")
        .unwrap();
    assert!(arm_explicit_deadline_resume(dir.path()).unwrap());
    let candidate_path = dir
        .path()
        .join("verification-recovery/accepted-report.json");
    let mut bytes = fs::read(&candidate_path).unwrap();
    bytes.push(b' ');
    fs::write(candidate_path, bytes).unwrap();
    let mut resumed = AcceptedCandidate::load(dir.path(), &binding, "revision-1")
        .unwrap()
        .unwrap();
    let application_owned = std::collections::BTreeSet::from([command.to_owned()]);
    assert!(
        consume_explicit_deadline_resume(&mut resumed, dir.path(), &application_owned).is_err()
    );
    assert!(resumed.in_flight.is_some());
}
