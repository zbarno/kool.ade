use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use crate::execution::contract::{EventPageRequestV1, ExecutionEventV1};

#[cfg(test)]
#[path = "journal/tests.rs"]
mod tests;

mod entries;
mod reader;
mod validation;

use entries::{
    event_filename, inspect_journal_entry, is_atomic_temp_name, parse_event_filename,
    within_journal_limits,
};
use reader::{load_events_and_digest_with_root, read_event_bytes};

const MAX_JOURNAL_EVENTS: usize = 65_536;
const MAX_JOURNAL_BYTES: u64 = 1024 * 1024 * 1024;
const MAX_EVENT_RECORD_BYTES: usize = 512 * 1024;

fn journal_path(state_root: &Path, task_id: &str, execution_id: &str) -> Result<PathBuf, String> {
    if !super::record::is_canonical_uuid(task_id) || !super::record::is_canonical_uuid(execution_id)
    {
        return Err("execution journal identity is invalid".into());
    }
    Ok(task_directory(state_root, task_id, false)?.join(format!("{execution_id}.events")))
}

fn task_directory(state_root: &Path, task_id: &str, create: bool) -> Result<PathBuf, String> {
    if !super::record::is_canonical_uuid(task_id) {
        return Err("execution journal task identity is invalid".into());
    }
    let root = state_root.to_path_buf();
    let executions = root.join("executions");
    let task = executions.join(task_id);
    for directory in [&root, &executions, &task] {
        if create {
            fs::create_dir_all(directory)
                .map_err(|_| "execution journal directory is unavailable")?;
        }
        match fs::symlink_metadata(directory) {
            Ok(metadata) if metadata.is_dir() && !metadata.file_type().is_symlink() => {}
            Ok(_) => return Err("execution journal directory is not trusted".into()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound && !create => {
                return Ok(task.clone());
            }
            Err(_) => return Err("execution journal directory is unavailable".into()),
        }
    }
    Ok(task)
}

/// Append one immutable event. Repeating the same sequence and content is
/// idempotent; a conflicting sequence or gap is rejected.
pub fn append_event(task_id: &str, event: &ExecutionEventV1) -> Result<(), String> {
    super::retention::with_retention_lock(|| append_event_locked(task_id, event))
}

fn append_event_locked(task_id: &str, event: &ExecutionEventV1) -> Result<(), String> {
    event.validate().map_err(|_| "execution event is invalid")?;
    let state_root = crate::persistence::state_root();
    let path = journal_path(&state_root, task_id, &event.execution_id)?;
    let task_id = path
        .parent()
        .and_then(|path| path.file_name())
        .and_then(|value| value.to_str())
        .ok_or_else(|| "execution journal task identity is invalid".to_owned())?;
    let parent = task_directory(&state_root, task_id, true)?;
    if path.parent() != Some(parent.as_path()) {
        return Err("execution journal parent changed".into());
    }
    if fs::symlink_metadata(&path).is_err() {
        fs::create_dir(&path).map_err(|_| "execution journal directory could not be created")?;
    }
    let directory_metadata =
        fs::symlink_metadata(&path).map_err(|_| "execution journal directory is unavailable")?;
    if !directory_metadata.is_dir() || directory_metadata.file_type().is_symlink() {
        return Err("execution journal path is not a real directory".into());
    }

    let mut entries = BTreeMap::new();
    let mut total_bytes = 0_u64;
    for entry in fs::read_dir(&path).map_err(|_| "execution journal could not be scanned")? {
        let entry = entry.map_err(|_| "execution journal could not be scanned")?;
        let Some((name, metadata)) = inspect_journal_entry(&entry)? else {
            continue;
        };
        let sequence = parse_event_filename(&name)?;
        if !metadata.is_file() || metadata.file_type().is_symlink() {
            return Err("execution journal entry is not a regular file".into());
        }
        if metadata.len() > MAX_EVENT_RECORD_BYTES as u64 {
            return Err("execution journal event exceeds its size limit".into());
        }
        total_bytes = total_bytes
            .checked_add(metadata.len())
            .ok_or_else(|| "execution journal size overflowed".to_owned())?;
        entries.insert(sequence, entry.path());
    }
    if entries.len() > MAX_JOURNAL_EVENTS || total_bytes > MAX_JOURNAL_BYTES {
        return Err("execution journal exceeds its retention limit".into());
    }
    let event_path = path.join(event_filename(event.sequence));
    if let Some(existing) = entries.get(&event.sequence) {
        let saved: ExecutionEventV1 = serde_json::from_slice(
            &read_event_bytes(existing).map_err(|_| "execution journal event could not be read")?,
        )
        .map_err(|_| "execution journal event is malformed")?;
        return if saved == *event {
            Ok(())
        } else {
            Err("execution journal sequence conflicts with saved content".into())
        };
    }
    let next_sequence = entries
        .last_key_value()
        .map_or(1, |(sequence, _)| sequence.saturating_add(1));
    if event.sequence != next_sequence {
        return Err("execution journal sequence is not contiguous".into());
    }
    let bytes = serde_json::to_vec(event).map_err(|_| "execution event could not be encoded")?;
    if !within_journal_limits(entries.len().saturating_add(1), total_bytes, bytes.len()) {
        return Err("execution journal exceeds its retention limit".into());
    }
    crate::artifacts::atomic_create_bytes(&event_path, &bytes)
        .map_err(|_| "execution event could not be committed to the journal".to_owned())
}

/// Read a bounded page after validating the entire journal's identity, size,
/// ordering and event contents.
pub fn load_events(
    task_id: &str,
    execution_id: &str,
    page: EventPageRequestV1,
) -> Result<Vec<ExecutionEventV1>, String> {
    load_events_with_root(
        &crate::persistence::state_root(),
        task_id,
        execution_id,
        page,
    )
}

pub(crate) fn load_events_with_root(
    state_root: &Path,
    task_id: &str,
    execution_id: &str,
    page: EventPageRequestV1,
) -> Result<Vec<ExecutionEventV1>, String> {
    load_events_and_digest_with_root(state_root, task_id, execution_id, page)
        .map(|(events, _)| events)
}

pub(super) fn validate_journal_with_root(
    state_root: &Path,
    task_id: &str,
    execution_id: &str,
) -> Result<(), String> {
    let current_digest = validation::content_digest(state_root, task_id, execution_id)?;
    if current_digest.as_ref().is_some_and(|digest| {
        super::validation_cache::journal_valid(state_root, task_id, execution_id, digest)
    }) {
        return Ok(());
    }
    let (_, validated_digest) = load_events_and_digest_with_root(
        state_root,
        task_id,
        execution_id,
        EventPageRequestV1 {
            after_sequence: 0,
            max_events: 1,
        },
    )?;
    if let Some(current_digest) = current_digest {
        if current_digest != validated_digest {
            return Err("execution journal changed during validation".into());
        }
        super::validation_cache::remember_journal(
            state_root,
            task_id,
            execution_id,
            &validated_digest,
        );
    }
    Ok(())
}

pub(super) fn validate_journal_uncached_with_root(
    state_root: &Path,
    task_id: &str,
    execution_id: &str,
) -> Result<(), String> {
    let _ = load_events_and_digest_with_root(
        state_root,
        task_id,
        execution_id,
        EventPageRequestV1 {
            after_sequence: 0,
            max_events: 1,
        },
    )?;
    Ok(())
}

pub fn journal_cursor(task_id: &str, execution_id: &str) -> Result<u64, String> {
    let _ = load_events(
        task_id,
        execution_id,
        EventPageRequestV1 {
            after_sequence: 0,
            max_events: 1,
        },
    )?;
    let path = journal_path(&crate::persistence::state_root(), task_id, execution_id)?;
    let mut last = 0_u64;
    let entries = match fs::read_dir(path) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(_) => return Err("execution journal could not be scanned".into()),
    };
    for entry in entries {
        let entry = entry.map_err(|_| "execution journal could not be scanned")?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| "execution journal filename is invalid")?;
        if is_atomic_temp_name(&name) {
            continue;
        }
        last = last.max(parse_event_filename(&name)?);
    }
    Ok(last)
}
