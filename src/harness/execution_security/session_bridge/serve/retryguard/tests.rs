use super::*;
use crate::persistence::execution_records::{
    ExecutionCleanupStateV1, ExecutionRecordStateV1, ExecutionWorkspaceEntryKindV1 as Kind,
    ExecutionWorkspaceEntryV1 as Entry,
};

#[path = "tests/persisted.rs"]
mod persisted;

fn entry(path: &str, digest: Option<char>) -> Entry {
    Entry {
        relative_path: path.into(),
        kind: Kind::File,
        sha256: digest.map(|byte| byte.to_string().repeat(64)),
        size_bytes: 1,
        mode: 0o644,
    }
}

fn directory(path: &str) -> Entry {
    Entry {
        relative_path: path.into(),
        kind: Kind::Directory,
        sha256: None,
        size_bytes: 0,
        mode: 0o755,
    }
}

fn result() -> crate::execution::contract::ExecutionResultV1 {
    crate::execution::contract::ExecutionResultV1 {
        schema_version: 1,
        execution_id: uuid::Uuid::new_v4().hyphenated().to_string(),
        exit_code: Some(0),
        signal: None,
        timed_out: false,
        cancelled: false,
        metrics: crate::execution::contract::ResourceMetricsV1 {
            cpu_millis: 0,
            peak_memory_bytes: 0,
            process_count: 0,
            disk_bytes: 0,
        },
        phase_timings: Default::default(),
        artifacts: Vec::new(),
        failure: None,
    }
}

fn record_with_result(
    result: crate::execution::contract::ExecutionResultV1,
    cleanup: ExecutionCleanupStateV1,
) -> crate::persistence::execution_records::ExecutionRecordV1 {
    use crate::persistence::execution_records::{
        DockerResourceUsageV1, ExecutionPhaseTimingsV1, ExecutionRecordV1,
    };
    ExecutionRecordV1 {
        schema_version: 1,
        execution_id: result.execution_id.clone(),
        request: None,
        project_id: uuid::Uuid::new_v4().hyphenated().to_string(),
        task_id: uuid::Uuid::new_v4().hyphenated().to_string(),
        target_id: "local".into(),
        controller_target_id: None,
        owner_instance_id: uuid::Uuid::new_v4().hyphenated().to_string(),
        container_name: None,
        workspace_lease_id: None,
        workspace_source_sha: "a".repeat(40),
        destination_sha: None,
        workspace_manifest: None,
        container_id: None,
        command_id: None,
        command_started: true,
        exit_code: result.exit_code,
        result: Some(result),
        image_digest: format!("sha256:{}", "b".repeat(64)),
        policy_version: "docker-policy-v1".into(),
        lease_generation: 1,
        lease_expires_at_unix_ms: Some(2_000),
        attempt: 1,
        state: ExecutionRecordStateV1::Succeeded,
        event_cursor: 0,
        output_bytes: 0,
        started_at_unix_ms: 10,
        updated_at_unix_ms: 20,
        ended_at_unix_ms: Some(20),
        artifacts: Vec::new(),
        docker_usage: DockerResourceUsageV1::default(),
        phase_timings: ExecutionPhaseTimingsV1::default(),
        cleanup,
    }
}

#[test]
fn release_cleanup_matches_the_collected_result_with_only_cleanup_timing_added() {
    let collected = result();
    let mut persisted = collected.clone();
    persisted.phase_timings.cleanup_ms = Some(7);
    let record = record_with_result(persisted.clone(), ExecutionCleanupStateV1::Complete);
    assert!(results_match_after_cleanup(&record, &collected));

    let pending = record_with_result(persisted.clone(), ExecutionCleanupStateV1::Pending);
    assert!(!results_match_after_cleanup(&pending, &collected));

    let mut altered = persisted;
    altered.exit_code = Some(1);
    let altered = record_with_result(altered, ExecutionCleanupStateV1::Complete);
    assert!(!results_match_after_cleanup(&altered, &collected));
}

#[test]
fn source_digest_sorts_ordinary_files_and_excludes_test_paths() {
    let base = [
        entry("src/z.rs", Some('b')),
        entry("src/tests/case.rs", Some('c')),
        entry("src/a.rs", Some('a')),
    ];
    let changed_test = [
        entry("src/a.rs", Some('a')),
        entry("src/z.rs", Some('b')),
        entry("src/tests/case.rs", Some('d')),
    ];
    let changed_source = [
        entry("src/a.rs", Some('e')),
        entry("src/z.rs", Some('b')),
        entry("src/tests/case.rs", Some('c')),
    ];
    assert_eq!(source_digest(&base), source_digest(&changed_test));
    assert_ne!(source_digest(&base), source_digest(&changed_source));
    assert_eq!(source_digest(&[entry("src/lib.rs", None)]), None);
}

#[test]
fn source_digest_accepts_a_valid_manifest_with_source_parent_directories() {
    let entries = vec![
        directory("src"),
        directory("src/app"),
        entry("src/app.rs", Some('a')),
        entry("src/app/main.rs", Some('b')),
        directory("src/app/root"),
        entry("src/app/root/self_improvement_test_support.rs", Some('c')),
    ];
    let mut record = record_with_result(result(), ExecutionCleanupStateV1::Pending);
    record.state = ExecutionRecordStateV1::Preparing;
    record.ended_at_unix_ms = None;
    record.result = None;
    record.exit_code = None;
    record.workspace_manifest = Some(entries.clone());
    assert!(record.validate().is_ok());
    assert!(source_digest(&entries).is_some());
    let changed_test_support = entries
        .iter()
        .cloned()
        .map(|mut entry| {
            if entry.relative_path == "src/app/root/self_improvement_test_support.rs" {
                entry.sha256 = Some("d".repeat(64));
            }
            entry
        })
        .collect::<Vec<_>>();
    assert!(record.validate().is_ok());
    assert_eq!(
        source_digest(&entries),
        source_digest(&changed_test_support)
    );
}

#[test]
fn source_digest_ignores_test_fixture_siblings_and_rejects_malformed_sources() {
    let source = entry("src/app.rs", Some('a'));
    let fixture = entry("src/app/conversation_tests/new_task/ticket.rs", Some('b'));
    let fixture_file = entry("src/app/story_fixture.rs", Some('c'));
    let ordinary = entry("src/app/conversation.rs", Some('d'));
    let base = [source.clone(), fixture.clone(), fixture_file.clone()];
    assert_eq!(
        source_digest(&base),
        source_digest(&[
            source.clone(),
            entry("src/app/conversation_tests/new_task/ticket.rs", Some('e')),
            fixture_file
        ])
    );
    assert_ne!(
        source_digest(&base),
        source_digest(&[source.clone(), fixture, ordinary])
    );

    for path in [
        "src/../secret.rs",
        "src//empty.rs",
        "src/app\\odd.rs",
        "src\\odd.rs",
        "src/./module.rs",
    ] {
        assert_eq!(
            source_digest(&[source.clone(), entry(path, Some('b'))]),
            None,
            "{path}"
        );
    }
    let mut directory_with_file_shape = entry("src/link.rs", Some('b'));
    directory_with_file_shape.kind = Kind::Directory;
    assert_eq!(source_digest(&[source, directory_with_file_shape]), None);
}

#[test]
fn source_digest_excludes_cfg_test_support_module_files() {
    let production = entry("src/app/root.rs", Some('a'));
    let support = entry("src/app/root/self_improvement_test_support.rs", Some('b'));
    let changed_support = entry("src/app/root/self_improvement_test_support.rs", Some('c'));
    assert_eq!(
        source_digest(&[production.clone(), support]),
        source_digest(&[production, changed_support])
    );
}
