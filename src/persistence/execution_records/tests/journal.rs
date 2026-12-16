use super::*;

#[test]
fn journal_cache_revalidates_same_size_changed_event_bytes() {
    // Production boundary: cached journal summaries may only match the exact
    // framed event bytes whose stream validation succeeded. A same-size edit
    // must miss the cache and reject the malformed event on every platform.
    use crate::execution::contract::{
        ExecutionEventKindV1, ExecutionEventV1, ExecutionLifecycleV1,
    };
    let root = tempfile::tempdir().unwrap();
    let task_id = uuid::Uuid::new_v4().hyphenated().to_string();
    let execution_id = uuid::Uuid::new_v4().hyphenated().to_string();
    let path = root
        .path()
        .join("executions")
        .join(&task_id)
        .join(format!("{execution_id}.events"));
    fs::create_dir_all(&path).unwrap();
    let event = ExecutionEventV1 {
        schema_version: 1,
        execution_id: execution_id.clone(),
        sequence: 1,
        timestamp_unix_ms: 10,
        event: ExecutionEventKindV1::Lifecycle {
            state: ExecutionLifecycleV1::Queued,
        },
    };
    let event_path = path.join("00000000000000000001.json");
    fs::write(&event_path, serde_json::to_vec(&event).unwrap()).unwrap();
    super::super::journal::validate_journal_with_root(root.path(), &task_id, &execution_id)
        .unwrap();

    let mut bytes = fs::read(&event_path).unwrap();
    let state_offset = bytes
        .windows(6)
        .position(|window| window == b"queued")
        .unwrap();
    bytes[state_offset..state_offset + 6].copy_from_slice(b"broken");
    fs::write(&event_path, &bytes).unwrap();
    assert_eq!(fs::metadata(&event_path).unwrap().len(), bytes.len() as u64);
    assert!(
        super::super::journal::validate_journal_with_root(root.path(), &task_id, &execution_id)
            .is_err()
    );
}

#[test]
fn root_scoped_journal_validation_reads_the_supplied_state_root() {
    let root = tempfile::tempdir().unwrap();
    let task_id = uuid::Uuid::new_v4().hyphenated().to_string();
    let execution_id = uuid::Uuid::new_v4().hyphenated().to_string();
    let journal = root
        .path()
        .join("executions")
        .join(&task_id)
        .join(format!("{execution_id}.events"));
    std::fs::create_dir_all(&journal).unwrap();
    std::fs::write(journal.join("00000000000000000001.json"), b"invalid").unwrap();

    let error =
        super::super::journal::validate_journal_with_root(root.path(), &task_id, &execution_id)
            .unwrap_err();
    assert!(error.contains("malformed"), "{error}");
}

#[test]
fn execution_event_journal_is_ordered_idempotent_and_resumable() {
    use crate::execution::contract::{
        EventPageRequestV1, ExecutionEventKindV1, ExecutionEventV1, ExecutionLifecycleV1,
    };

    let root = std::env::temp_dir().join(format!(
        "koolade-execution-journal-{}",
        uuid::Uuid::new_v4()
    ));
    let _home = crate::test_support::KooladeHomeGuard::set(&root);
    let task_id = uuid::Uuid::new_v4().hyphenated().to_string();
    let execution_id = uuid::Uuid::new_v4().hyphenated().to_string();
    let event = ExecutionEventV1 {
        schema_version: 1,
        execution_id: execution_id.clone(),
        sequence: 1,
        timestamp_unix_ms: 10,
        event: ExecutionEventKindV1::Lifecycle {
            state: ExecutionLifecycleV1::Queued,
        },
    };
    append_event(&task_id, &event).unwrap();
    append_event(&task_id, &event).unwrap();
    assert_eq!(
        load_events(
            &task_id,
            &execution_id,
            EventPageRequestV1 {
                after_sequence: 0,
                max_events: 256,
            },
        )
        .unwrap(),
        vec![event.clone()]
    );
    assert!(
        load_events(
            &task_id,
            &execution_id,
            EventPageRequestV1 {
                after_sequence: 1,
                max_events: 256,
            },
        )
        .unwrap()
        .is_empty()
    );

    let mut conflicting = event;
    conflicting.timestamp_unix_ms += 1;
    assert!(append_event(&task_id, &conflicting).is_err());
}

#[test]
fn execution_event_journal_reports_bounded_validator_reason() {
    use crate::execution::contract::{
        EventPageRequestV1, ExecutionEventKindV1, ExecutionEventV1, ExecutionLifecycleV1,
    };

    let root = std::env::temp_dir().join(format!(
        "koolade-execution-journal-invalid-{}",
        uuid::Uuid::new_v4()
    ));
    let _home = crate::test_support::KooladeHomeGuard::set(&root);
    let task_id = uuid::Uuid::new_v4().hyphenated().to_string();
    let execution_id = uuid::Uuid::new_v4().hyphenated().to_string();
    for (sequence, timestamp_unix_ms, state) in [
        (1, 10, ExecutionLifecycleV1::Queued),
        (2, 9, ExecutionLifecycleV1::Preparing),
    ] {
        append_event(
            &task_id,
            &ExecutionEventV1 {
                schema_version: 1,
                execution_id: execution_id.clone(),
                sequence,
                timestamp_unix_ms,
                event: ExecutionEventKindV1::Lifecycle { state },
            },
        )
        .unwrap();
    }

    let error = load_events(
        &task_id,
        &execution_id,
        EventPageRequestV1 {
            after_sequence: 0,
            max_events: 256,
        },
    )
    .unwrap_err();
    assert!(error.contains("event timestamp moved backwards"), "{error}");
    assert!(error.len() < 256, "{error}");
    assert!(!error.contains(root.to_str().unwrap()));
}
