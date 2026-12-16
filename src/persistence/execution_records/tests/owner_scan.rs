use super::super::{owner::unfinished_for_owner_at, retention::with_retention_lock_path};
use std::{fs, sync::mpsc, time::Duration};

#[test]
#[ignore = "explicit large recovery benchmark: 500 terminal records with journals"]
fn recovery_reuses_500_terminal_record_decodes_and_invalidates_replaced_bytes() {
    use crate::execution::contract::{
        ExecutionEventKindV1, ExecutionEventV1, ExecutionLifecycleV1,
    };
    use std::time::Instant;
    let root = tempfile::tempdir().unwrap();
    let owner = uuid::Uuid::new_v4().hyphenated().to_string();
    let target_bytes = 830 * 1024;
    let mut template = super::record();
    template.owner_instance_id = owner.clone();
    template.state = super::super::ExecutionRecordStateV1::Succeeded;
    template.cleanup = super::super::ExecutionCleanupStateV1::Complete;
    template.ended_at_unix_ms = Some(20);
    template.updated_at_unix_ms = 20;
    template.event_cursor = 16;
    let file_count: usize = 2_300;
    let mut padding_len = 130;
    loop {
        let mut padding = "component_manifest_snapshot_".repeat(padding_len / 28);
        padding.push_str(&"x".repeat(padding_len % 28));
        let mut manifest = vec![
            workspace_entry("src", false),
            workspace_entry("src/components", false),
        ];
        for group in 0..file_count.div_ceil(25) {
            manifest.push(workspace_entry(
                &format!("src/components/group_{group:03}"),
                false,
            ));
        }
        for index in 0..file_count {
            let group = index / 25;
            manifest.push(workspace_entry(
                &format!("src/components/group_{group:03}/fixture_{index:04}_{padding}.json"),
                true,
            ));
        }
        template.workspace_manifest = Some(manifest);
        let size = serde_json::to_vec(&template).unwrap().len();
        if (target_bytes..target_bytes + 4096).contains(&size) {
            break;
        }
        if size < target_bytes {
            padding_len += ((target_bytes - size) / file_count).max(1);
        } else {
            padding_len = padding_len.saturating_sub(((size - target_bytes) / file_count).max(1));
        }
        assert!(
            padding_len < 4096,
            "fixture record must remain under its production size limit"
        );
    }
    let record_bytes = serde_json::to_vec(&template).unwrap().len();
    assert!((target_bytes..target_bytes + 4096).contains(&record_bytes));
    let output_chunk = "o".repeat(64 * 1024);
    #[cfg(unix)]
    let mut total_fixture_journal_bytes = 0_u64;
    for _ in 0..500 {
        let mut record = template.clone();
        record.task_id = uuid::Uuid::new_v4().hyphenated().to_string();
        record.execution_id = uuid::Uuid::new_v4().hyphenated().to_string();
        super::super::save_at(root.path(), &record).unwrap();
        let journal = root
            .path()
            .join("executions")
            .join(&record.task_id)
            .join(format!("{}.events", record.execution_id));
        fs::create_dir_all(&journal).unwrap();
        let mut events = vec![
            ExecutionEventKindV1::Lifecycle {
                state: ExecutionLifecycleV1::Queued,
            },
            ExecutionEventKindV1::Lifecycle {
                state: ExecutionLifecycleV1::Preparing,
            },
            ExecutionEventKindV1::Lifecycle {
                state: ExecutionLifecycleV1::Running,
            },
        ];
        events.extend((0..11).map(|_| ExecutionEventKindV1::Stdout {
            chunk: output_chunk.clone(),
        }));
        events.push(ExecutionEventKindV1::Lifecycle {
            state: ExecutionLifecycleV1::Collecting,
        });
        events.push(ExecutionEventKindV1::Lifecycle {
            state: ExecutionLifecycleV1::Succeeded,
        });
        for (index, event) in events.into_iter().enumerate() {
            let sequence = index as u64 + 1;
            let event = ExecutionEventV1 {
                schema_version: 1,
                execution_id: record.execution_id.clone(),
                sequence,
                timestamp_unix_ms: 20,
                event,
            };
            let bytes = serde_json::to_vec(&event).unwrap();
            #[cfg(unix)]
            {
                total_fixture_journal_bytes += bytes.len() as u64;
            }
            fs::write(journal.join(format!("{sequence:020}.json")), bytes).unwrap();
        }
    }
    let before = super::super::validation_cache::counters(root.path());
    let cold_start = Instant::now();
    assert!(
        unfinished_for_owner_at(root.path(), &owner)
            .unwrap()
            .is_empty()
    );
    let cold = cold_start.elapsed();
    let cold_counts = super::super::validation_cache::counters(root.path());
    let warm_start = Instant::now();
    assert!(
        unfinished_for_owner_at(root.path(), &owner)
            .unwrap()
            .is_empty()
    );
    let warm = warm_start.elapsed();
    let warm_counts = super::super::validation_cache::counters(root.path());
    let retention_start = Instant::now();
    super::super::retention::prune_completed_with_limits(
        &root.path().join("executions"),
        500,
        u64::MAX,
        &owner,
        None,
    )
    .unwrap();
    let retention = retention_start.elapsed();
    let retention_counts = super::super::validation_cache::counters(root.path());
    assert_eq!(
        retention_counts.0 - warm_counts.0,
        500,
        "retention reuses record summaries"
    );
    #[cfg(unix)]
    assert_eq!(
        retention_counts.2 - warm_counts.2,
        500,
        "retention reuses validated journals"
    );
    assert_eq!(cold_counts.1 - before.1, 500, "cold decode count");
    assert_eq!(warm_counts.0 - cold_counts.0, 500, "warm record cache hits");
    assert_eq!(
        warm_counts.1, cold_counts.1,
        "warm scan skips JSON decoding"
    );
    assert_eq!(warm_counts.5, 500, "all record and journal pairs must fit");
    assert!(warm_counts.6 <= 8 * 1024 * 1024, "cache storage is bounded");
    assert_eq!(
        warm_counts.3 - cold_counts.3,
        500 * record_bytes as u64,
        "warm scan hashes each exact record body"
    );
    #[cfg(unix)]
    assert_eq!(
        warm_counts.2 - cold_counts.2,
        500,
        "warm journal cache hits"
    );
    #[cfg(unix)]
    {
        assert_eq!(
            warm_counts.4 - cold_counts.4,
            total_fixture_journal_bytes,
            "warm pass hashes each journal once"
        );
    }

    let record_path = fs::read_dir(root.path().join("executions"))
        .unwrap()
        .filter_map(Result::ok)
        .find(|entry| entry.file_type().unwrap().is_dir())
        .unwrap()
        .path();
    let file = fs::read_dir(&record_path)
        .unwrap()
        .filter_map(Result::ok)
        .find(|entry| {
            entry
                .path()
                .extension()
                .is_some_and(|extension| extension == "json")
        })
        .unwrap()
        .path();
    let mut bytes = fs::read(&file).unwrap();
    bytes[0] = b'x';
    fs::write(&file, bytes).unwrap();
    assert!(
        unfinished_for_owner_at(root.path(), &owner).is_err(),
        "changed malformed bytes must be decoded and rejected"
    );
    eprintln!(
        "500-record recovery and retention ({} KiB records, 2,300 manifest files each, plus journals): cold={cold:?}, warm={warm:?}, warm_retention={retention:?}, cold_decodes={}, warm_record_hits={}, warm_journal_hits={}, cold_record_bytes={}, warm_record_bytes={}, cold_journal_bytes={}, warm_journal_bytes={}, retention_journal_bytes={}",
        record_bytes / 1024,
        cold_counts.1 - before.1,
        warm_counts.0 - cold_counts.0,
        warm_counts.2 - cold_counts.2,
        cold_counts.3 - before.3,
        warm_counts.3 - cold_counts.3,
        cold_counts.4 - before.4,
        warm_counts.4 - cold_counts.4,
        retention_counts.4 - warm_counts.4,
    );
}

fn workspace_entry(path: &str, file: bool) -> super::super::ExecutionWorkspaceEntryV1 {
    super::super::ExecutionWorkspaceEntryV1 {
        relative_path: path.to_owned(),
        kind: if file {
            super::super::ExecutionWorkspaceEntryKindV1::File
        } else {
            super::super::ExecutionWorkspaceEntryKindV1::Directory
        },
        sha256: file.then(|| "a".repeat(64)),
        size_bytes: 0,
        mode: if file { 0o644 } else { 0o755 },
    }
}

#[test]
fn owner_recovery_waits_for_atomic_record_writes() {
    // Production boundary: recovery must not inspect a record directory while
    // an atomic writer has a temporary sibling file. This prevents a valid
    // worker health probe from failing during concurrent execution updates.
    // Two threads and a temporary state root exercise the shared OS lock only.
    let root = tempfile::tempdir().unwrap();
    let record = super::record();
    let task_directory = root.path().join("executions").join(&record.task_id);
    fs::create_dir_all(&task_directory).unwrap();
    let temporary = task_directory.join(format!(
        ".{}.json.{}-0.koolade.tmp",
        record.execution_id,
        std::process::id()
    ));
    fs::write(&temporary, serde_json::to_vec(&record).unwrap()).unwrap();
    let final_path = task_directory.join(format!("{}.json", record.execution_id));
    let lock_path = root.path().join("execution-retention.lock");
    let (started_tx, started_rx) = mpsc::channel();
    let (result_tx, result_rx) = mpsc::channel();
    let mut scan_thread = None;

    with_retention_lock_path(&lock_path, || {
        let scan_root = root.path().to_path_buf();
        let owner = record.owner_instance_id.clone();
        scan_thread = Some(std::thread::spawn(move || {
            started_tx.send(()).unwrap();
            result_tx
                .send(unfinished_for_owner_at(&scan_root, &owner))
                .unwrap();
        }));
        started_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("recovery thread should start");
        assert!(matches!(
            result_rx.recv_timeout(Duration::from_millis(50)),
            Err(mpsc::RecvTimeoutError::Timeout)
        ));
        fs::rename(&temporary, &final_path).unwrap();
        Ok(())
    })
    .unwrap();

    assert_eq!(
        result_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("recovery should finish after the atomic rename")
            .unwrap(),
        vec![record]
    );
    scan_thread.unwrap().join().unwrap();
}
