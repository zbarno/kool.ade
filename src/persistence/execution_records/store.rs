use std::{fs, io::Read, path::PathBuf};
mod display_index;
#[cfg(test)]
use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock},
};

#[cfg(test)]
pub(crate) static LOAD_COUNTS: OnceLock<Mutex<HashMap<String, usize>>> = OnceLock::new();

use super::{ExecutionRecordV1, record::is_canonical_uuid};

pub(super) enum ScannedRecord {
    Terminal(super::validation_cache::TerminalRecordSummary),
    Other(Box<ExecutionRecordV1>),
}

pub(super) const MAX_RECORD_BYTES: u64 = 1024 * 1024;

fn record_path(record: &ExecutionRecordV1) -> PathBuf {
    crate::persistence::state_root()
        .join("executions")
        .join(&record.task_id)
        .join(format!("{}.json", record.execution_id))
}

/// Atomically save a validated execution record under application-owned state.
pub fn save(record: &ExecutionRecordV1) -> Result<(), String> {
    save_with_held_task_lock(record, None)
}

pub(crate) fn save_with_held_task_lock(
    record: &ExecutionRecordV1,
    held_task_lock: Option<&super::ExecutionTaskLock>,
) -> Result<(), String> {
    record.validate()?;
    if held_task_lock.is_some_and(|guard| guard.task_id() != record.task_id.as_str()) {
        return Err("execution retention held task lock identity does not match record".into());
    }
    let bytes = serde_json::to_vec(record).map_err(|error| error.to_string())?;
    if bytes.len() as u64 > MAX_RECORD_BYTES {
        return Err("execution record exceeds its size limit".into());
    }
    let owner = is_terminal_and_clean(record)
        .then(super::owner::owner_instance_id)
        .transpose()?;
    super::retention::with_retention_lock(|| {
        persist_record(record, &bytes)?;
        if let Some(owner) = owner {
            super::retention::prune_completed_locked_with_held_task(
                &owner,
                &record.task_id,
                &record.execution_id,
                held_task_lock,
            )?;
        }
        Ok(())
    })?;
    Ok(())
}

#[cfg(test)]
pub(crate) fn save_at(
    state_root: &std::path::Path,
    record: &ExecutionRecordV1,
) -> Result<(), String> {
    record.validate()?;
    let path = state_root
        .join("executions")
        .join(&record.task_id)
        .join(format!("{}.json", record.execution_id));
    let bytes = serde_json::to_vec(record).map_err(|error| error.to_string())?;
    crate::artifacts::atomic_write_bytes(&path, &bytes).map_err(|error| error.to_string())
}

fn persist_record(record: &ExecutionRecordV1, bytes: &[u8]) -> Result<(), String> {
    crate::artifacts::atomic_write_bytes(&record_path(record), bytes)
        .map_err(|error| error.to_string())
}

fn is_terminal_and_clean(record: &ExecutionRecordV1) -> bool {
    matches!(
        record.state,
        super::ExecutionRecordStateV1::Succeeded
            | super::ExecutionRecordStateV1::Failed
            | super::ExecutionRecordStateV1::Cancelled
            | super::ExecutionRecordStateV1::Interrupted
    ) && record.cleanup == super::ExecutionCleanupStateV1::Complete
}

/// Load a task's execution record. Malformed or unsupported records fail closed.
pub fn load(task_id: &str, execution_id: &str) -> Result<Option<ExecutionRecordV1>, String> {
    load_at(&crate::persistence::state_root(), task_id, execution_id)
}

pub(crate) fn load_at(
    state_root: &std::path::Path,
    task_id: &str,
    execution_id: &str,
) -> Result<Option<ExecutionRecordV1>, String> {
    #[cfg(test)]
    LOAD_COUNTS
        .get_or_init(Default::default)
        .lock()
        .unwrap()
        .entry(task_id.to_owned())
        .and_modify(|count| *count += 1)
        .or_insert(1);
    if !is_canonical_uuid(task_id) || !is_canonical_uuid(execution_id) {
        return Err("execution record lookup identity is invalid".into());
    }
    let path = record_path_at(state_root, task_id, execution_id);
    let Some(bytes) = read_record_bytes(path)? else {
        return Ok(None);
    };
    let record: ExecutionRecordV1 =
        serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
    record.validate()?;
    if record.task_id != task_id || record.execution_id != execution_id {
        return Err("execution record path does not match its identity".into());
    }
    Ok(Some(record))
}

pub(super) fn load_for_scan_at(
    state_root: &std::path::Path,
    task_id: &str,
    execution_id: &str,
) -> Result<Option<ScannedRecord>, String> {
    if !is_canonical_uuid(task_id) || !is_canonical_uuid(execution_id) {
        return Err("execution record lookup identity is invalid".into());
    }
    let Some(file) = open_record_file(record_path_at(state_root, task_id, execution_id))? else {
        return Ok(None);
    };
    let bytes = read_file_bytes(file)?;
    let record_digest = super::validation_cache::digest(&bytes);
    #[cfg(test)]
    super::validation_cache::record_bytes_read(state_root, bytes.len());
    if let Some(summary) =
        super::validation_cache::terminal_summary(state_root, task_id, execution_id, &record_digest)
    {
        return Ok(Some(ScannedRecord::Terminal(summary)));
    }
    let record: ExecutionRecordV1 =
        serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
    record.validate()?;
    if record.task_id != task_id || record.execution_id != execution_id {
        return Err("execution record path does not match its identity".into());
    }
    if is_terminal_and_clean(&record) {
        let summary = super::validation_cache::TerminalRecordSummary {
            owner_instance_id: record.owner_instance_id,
            updated_at_unix_ms: record.updated_at_unix_ms,
        };
        super::validation_cache::remember_terminal(
            state_root,
            task_id,
            execution_id,
            &record_digest,
            summary.clone(),
        );
        return Ok(Some(ScannedRecord::Terminal(summary)));
    }
    Ok(Some(ScannedRecord::Other(Box::new(record))))
}

pub(super) fn record_path_at(
    state_root: &std::path::Path,
    task_id: &str,
    execution_id: &str,
) -> PathBuf {
    state_root
        .join("executions")
        .join(task_id)
        .join(format!("{execution_id}.json"))
}

pub(super) fn read_record_bytes(path: PathBuf) -> Result<Option<Vec<u8>>, String> {
    let Some(file) = open_record_file(path)? else {
        return Ok(None);
    };
    read_file_bytes(file).map(Some)
}

fn open_record_file(path: PathBuf) -> Result<Option<fs::File>, String> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = match options.open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.to_string()),
    };
    let metadata = file.metadata().map_err(|error| error.to_string())?;
    if !metadata.is_file() || metadata.file_type().is_symlink() {
        return Err("execution record is not a regular file".into());
    }
    if metadata.len() > MAX_RECORD_BYTES {
        return Err("execution record exceeds its size limit".into());
    }
    Ok(Some(file))
}

fn read_file_bytes(file: fs::File) -> Result<Vec<u8>, String> {
    let metadata = file.metadata().map_err(|error| error.to_string())?;
    if !metadata.is_file() || metadata.file_type().is_symlink() {
        return Err("execution record is not a regular file".into());
    }
    if metadata.len() > MAX_RECORD_BYTES {
        return Err("execution record exceeds its size limit".into());
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    file.take(MAX_RECORD_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 > MAX_RECORD_BYTES {
        return Err("execution record exceeds its size limit".into());
    }
    Ok(bytes)
}

/// Load the most recently updated durable execution record for a task.
pub fn latest_for_task(task_id: &str) -> Result<Option<ExecutionRecordV1>, String> {
    latest_for_task_at(&crate::persistence::state_root(), task_id)
}

fn latest_for_task_at(
    root: &std::path::Path,
    task_id: &str,
) -> Result<Option<ExecutionRecordV1>, String> {
    if !is_canonical_uuid(task_id) {
        return Err("execution record lookup identity is invalid".into());
    }
    let directory = root.join("executions").join(task_id);
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.to_string()),
    };
    let mut latest: Option<ExecutionRecordV1> = None;
    for entry in entries {
        let entry = entry.map_err(|error| error.to_string())?;
        if !entry
            .file_type()
            .map_err(|error| error.to_string())?
            .is_file()
        {
            continue;
        }
        let path = entry.path();
        if path.extension().and_then(|extension| extension.to_str()) != Some("json") {
            continue;
        }
        let Some(execution_id) = path.file_stem().and_then(|name| name.to_str()) else {
            continue;
        };
        if !is_canonical_uuid(execution_id) {
            continue;
        }
        let Some(record) = load_at(root, task_id, execution_id)? else {
            continue;
        };
        if latest.as_ref().is_none_or(|current| {
            (record.updated_at_unix_ms, record.started_at_unix_ms)
                > (current.updated_at_unix_ms, current.started_at_unix_ms)
        }) {
            latest = Some(record);
        }
    }
    Ok(latest)
}

/// Display-only lookup backed by a bounded metadata index. Every call checks
/// filesystem metadata, so local writes, removals, corruption and external
/// replacement invalidate the relevant entry before the selected record is
/// loaded through the normal validating loader.
pub fn latest_for_task_display(task_id: &str) -> Result<Option<ExecutionRecordV1>, String> {
    display_index::latest_for_task_display(task_id)
}

#[cfg(test)]
pub(crate) fn latest_for_task_display_at_for_test(
    root: &std::path::Path,
    task_id: &str,
) -> Result<Option<ExecutionRecordV1>, String> {
    display_index::latest_for_task_display_at_for_test(root, task_id)
}
