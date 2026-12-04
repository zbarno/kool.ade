use super::*;

fn artifact(size_bytes: u64) -> ArtifactManifestEntryV1 {
    ArtifactManifestEntryV1 {
        relative_path: "result.json".into(),
        size_bytes,
        sha256: "a".repeat(64),
        media_type: "application/json".into(),
    }
}

fn result(artifacts: Vec<ArtifactManifestEntryV1>) -> ExecutionResultV1 {
    ExecutionResultV1 {
        schema_version: 1,
        execution_id: uuid::Uuid::new_v4().hyphenated().to_string(),
        exit_code: Some(0),
        signal: None,
        timed_out: false,
        cancelled: false,
        metrics: ResourceMetricsV1 {
            cpu_millis: 0,
            peak_memory_bytes: 0,
            process_count: 0,
            disk_bytes: 0,
        },
        phase_timings: Default::default(),
        artifacts,
        failure: None,
    }
}

#[test]
fn artifact_manifest_enforces_entry_count_and_aggregate_byte_quotas() {
    assert!(result(vec![artifact(0); 256]).validate().is_ok());
    assert!(result(vec![artifact(0); 257]).validate().is_err());

    let aggregate_limit = 1024 * 1024 * 1024;
    assert!(
        result(vec![artifact(aggregate_limit), artifact(0)])
            .validate()
            .is_ok()
    );
    assert!(
        result(vec![artifact(aggregate_limit), artifact(1)])
            .validate()
            .is_err()
    );
}

#[test]
fn legacy_results_default_phase_timings_and_new_results_validate_them() {
    let mut current = result(Vec::new());
    current.phase_timings.image_preparation_ms = Some(13);
    let mut encoded = serde_json::to_value(&current).unwrap();
    encoded.as_object_mut().unwrap().remove("phase_timings");
    let restored: ExecutionResultV1 = serde_json::from_value(encoded).unwrap();
    assert!(restored.phase_timings.is_empty());

    current.phase_timings.cleanup_ms = Some(24 * 60 * 60 * 1000 + 1);
    assert!(current.validate().is_err());
}

#[test]
fn only_a_completed_unsuccessful_command_is_a_failed_project_check() {
    let mut completed = result(Vec::new());
    assert_eq!(completed.unsuccessful_command_exit(), None);
    completed.exit_code = Some(1);
    assert_eq!(completed.unsuccessful_command_exit(), Some(1));
    completed.failure = Some(ExecutionError::unsuccessful_command());
    assert_eq!(completed.unsuccessful_command_exit(), Some(1));
    for incomplete in [
        ExecutionResultV1 {
            timed_out: true,
            ..completed.clone()
        },
        ExecutionResultV1 {
            cancelled: true,
            ..completed.clone()
        },
        ExecutionResultV1 {
            signal: Some(9),
            exit_code: None,
            ..completed.clone()
        },
        ExecutionResultV1 {
            exit_code: None,
            ..completed.clone()
        },
        ExecutionResultV1 {
            failure: Some(ExecutionError::new(
                ExecutionErrorKind::ExecutionFailed,
                "workspace synchronization failed",
                false,
            )),
            ..completed
        },
    ] {
        assert_eq!(incomplete.unsuccessful_command_exit(), None);
    }
}
