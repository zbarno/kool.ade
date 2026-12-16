use std::{collections::BTreeMap, fs, io::Read, path::Path};

use crate::execution::contract::{EventPageRequestV1, EventStreamValidator, ExecutionEventV1};

use super::{
    MAX_EVENT_RECORD_BYTES, MAX_JOURNAL_BYTES, MAX_JOURNAL_EVENTS, inspect_journal_entry,
    journal_path, parse_event_filename,
};

pub(super) fn load_events_and_digest_with_root(
    state_root: &Path,
    task_id: &str,
    execution_id: &str,
    page: EventPageRequestV1,
) -> Result<(Vec<ExecutionEventV1>, [u8; 32]), String> {
    use sha2::Digest;
    if !(1..=256).contains(&page.max_events) {
        return Err("execution journal page size is invalid".into());
    }
    let path = journal_path(state_root, task_id, execution_id)?;
    let metadata = match fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let mut hasher = sha2::Sha256::new();
            hasher.update(b"koolade-execution-journal-v1\0");
            return Ok((Vec::new(), hasher.finalize().into()));
        }
        Err(_) => return Err("execution journal path could not be inspected".into()),
    };
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err("execution journal path is not a real directory".into());
    }
    let mut entries = BTreeMap::new();
    let mut total_bytes = 0_u64;
    for entry in fs::read_dir(path).map_err(|_| "execution journal could not be scanned")? {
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
    let mut events = Vec::new();
    let mut validator = EventStreamValidator::default();
    let mut hasher = sha2::Sha256::new();
    hasher.update(b"koolade-execution-journal-v1\0");
    for (expected, (sequence, file)) in entries.iter().enumerate() {
        if *sequence != expected as u64 + 1 {
            return Err("execution journal sequence has a gap".into());
        }
        let event_bytes =
            read_event_bytes(file).map_err(|_| "execution journal event could not be read")?;
        hasher.update(sequence.to_be_bytes());
        hasher.update((event_bytes.len() as u64).to_be_bytes());
        hasher.update(&event_bytes);
        #[cfg(test)]
        super::super::validation_cache::journal_bytes_read(state_root, event_bytes.len());
        let event: ExecutionEventV1 = serde_json::from_slice(&event_bytes)
            .map_err(|_| "execution journal event is malformed")?;
        event
            .validate()
            .map_err(|_| "execution journal event is invalid")?;
        validator
            .accept(&event)
            .map_err(|error| format!("execution journal event order is invalid: {error}"))?;
        if event.sequence != *sequence || event.execution_id != execution_id {
            return Err("execution journal event identity does not match its path".into());
        }
        if event.sequence > page.after_sequence && events.len() < usize::from(page.max_events) {
            events.push(event);
        }
    }
    Ok((events, hasher.finalize().into()))
}

pub(super) fn read_event_bytes(path: &Path) -> Result<Vec<u8>, String> {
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
    let file = options.open(path).map_err(|error| error.to_string())?;
    let metadata = file.metadata().map_err(|error| error.to_string())?;
    if !metadata.is_file() || metadata.file_type().is_symlink() {
        return Err("execution journal event is not a regular file".into());
    }
    if metadata.len() > MAX_EVENT_RECORD_BYTES as u64 {
        return Err("execution journal event exceeds its size limit".into());
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    file.take(MAX_EVENT_RECORD_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() > MAX_EVENT_RECORD_BYTES {
        return Err("execution journal event exceeds its size limit".into());
    }
    Ok(bytes)
}
