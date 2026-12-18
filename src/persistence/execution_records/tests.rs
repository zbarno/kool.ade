use std::fs;

#[path = "tests/telemetry.rs"]
mod telemetry;

use super::*;

fn record() -> ExecutionRecordV1 {
    ExecutionRecordV1 {
        schema_version: super::record::SCHEMA_VERSION,
        execution_id: uuid::Uuid::new_v4().hyphenated().to_string(),
        request: None,
        project_id: uuid::Uuid::new_v4().hyphenated().to_string(),
        task_id: uuid::Uuid::new_v4().hyphenated().to_string(),
        target_id: "local".into(),
        controller_target_id: None,
        owner_instance_id: uuid::Uuid::new_v4().hyphenated().to_string(),
        container_name: Some("koolade-exec-test".into()),
        workspace_lease_id: None,
        workspace_source_sha: "a".repeat(40),
        destination_sha: None,
        workspace_manifest: None,
        container_id: None,
        command_id: None,
        command_started: false,
        result: None,
        image_digest: format!("sha256:{}", "b".repeat(64)),
        policy_version: "docker-policy-v1".into(),
        lease_generation: 1,
        lease_expires_at_unix_ms: Some(2_000),
        attempt: 1,
        state: ExecutionRecordStateV1::Preparing,
        event_cursor: 0,
        output_bytes: 0,
        started_at_unix_ms: 10,
        updated_at_unix_ms: 10,
        ended_at_unix_ms: None,
        exit_code: None,
        artifacts: Vec::new(),
        docker_usage: DockerResourceUsageV1::default(),
        phase_timings: ExecutionPhaseTimingsV1::default(),
        cleanup: ExecutionCleanupStateV1::Pending,
    }
}

#[test]
fn pre_command_recovery_rejects_legacy_records_without_explicit_boundary() {
    let root = tempfile::tempdir().unwrap();
    let mut saved = record();
    saved.state = ExecutionRecordStateV1::Failed;
    saved.ended_at_unix_ms = Some(10);
    saved.cleanup = ExecutionCleanupStateV1::Complete;
    let task = saved.task_id.clone();
    let execution = saved.execution_id.clone();
    super::store::save_at(root.path(), &saved).unwrap();
    let path = root
        .path()
        .join("executions")
        .join(&task)
        .join(format!("{execution}.json"));
    let mut raw = serde_json::to_value(&saved).unwrap();
    raw.as_object_mut().unwrap().remove("command_started");
    fs::write(&path, serde_json::to_vec(&raw).unwrap()).unwrap();
    assert_eq!(
        super::pre_command_evidence::load_for_pre_command_failure_at(
            root.path(),
            &task,
            &execution,
        )
        .unwrap_err(),
        "execution record lacks explicit command-start or output evidence"
    );
    let mut raw = serde_json::to_value(&saved).unwrap();
    raw.as_object_mut().unwrap().remove("command_id");
    fs::write(&path, serde_json::to_vec(&raw).unwrap()).unwrap();
    assert_eq!(
        super::pre_command_evidence::load_for_pre_command_failure_at(
            root.path(),
            &task,
            &execution,
        )
        .unwrap_err(),
        "execution record lacks explicit command-start or output evidence"
    );
}

#[path = "tests/journal.rs"]
mod journal;

#[path = "tests/owner_scan.rs"]
mod owner_scan;

#[path = "tests/record_store.rs"]
mod record_store;

#[path = "tests/record_validation.rs"]
mod record_validation;
