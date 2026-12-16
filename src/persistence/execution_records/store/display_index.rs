use std::{
    collections::HashMap,
    fs,
    path::Path,
    sync::{Mutex, OnceLock},
};

use super::super::{ExecutionRecordV1, record::is_canonical_uuid};

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
struct Key {
    root: std::path::PathBuf,
    task_id: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Stamp {
    len: u64,
    modified: std::time::SystemTime,
    #[cfg(unix)]
    device: u64,
    #[cfg(unix)]
    inode: u64,
    #[cfg(unix)]
    changed_seconds: i64,
    #[cfg(unix)]
    changed_nanoseconds: i64,
}

#[derive(Clone, Debug)]
struct RecordMetadata {
    stamp: Stamp,
    order: (u64, u64),
}

#[derive(Clone, Default)]
struct Index {
    files: HashMap<String, RecordMetadata>,
}

static INDEXES: OnceLock<Mutex<HashMap<Key, Index>>> = OnceLock::new();
const MAX_INDEXES: usize = 64;
const MAX_RECORDS_PER_INDEX: usize = 2_048;

pub(super) fn latest_for_task_display(task_id: &str) -> Result<Option<ExecutionRecordV1>, String> {
    if !is_canonical_uuid(task_id) {
        return Err("execution record lookup identity is invalid".into());
    }
    lookup_at(&crate::persistence::state_root(), task_id)
}

fn lookup_at(root: &Path, task_id: &str) -> Result<Option<ExecutionRecordV1>, String> {
    let key = Key {
        root: root.to_path_buf(),
        task_id: task_id.to_owned(),
    };
    let directory = root.join("executions").join(task_id);
    let entries = match fs::read_dir(&directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            remove_index(&key);
            return Ok(None);
        }
        Err(error) => return Err(error.to_string()),
    };
    let mut current = HashMap::new();
    let mut ordered_ids = Vec::new();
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
        let Some(id) = path.file_stem().and_then(|name| name.to_str()) else {
            continue;
        };
        if !is_canonical_uuid(id) {
            continue;
        }
        let metadata = match entry.metadata() {
            Ok(metadata) => metadata,
            Err(_) => return super::latest_for_task_at(root, task_id),
        };
        let Some(stamp) = stamp(&metadata) else {
            return super::latest_for_task_at(root, task_id);
        };
        current.insert(id.to_owned(), stamp);
        ordered_ids.push(id.to_owned());
        if current.len() > MAX_RECORDS_PER_INDEX {
            remove_index(&key);
            return super::latest_for_task_at(root, task_id);
        }
    }

    let indexes = INDEXES.get_or_init(|| Mutex::new(HashMap::new()));
    let previous = {
        let mut indexes_guard = indexes
            .lock()
            .map_err(|_| "execution record display index is unavailable".to_string())?;
        if !indexes_guard.contains_key(&key) && indexes_guard.len() >= MAX_INDEXES {
            indexes_guard.clear();
        }
        indexes_guard.get(&key).cloned().unwrap_or_default()
    };
    // The process-wide lock is released before opening or validating records.
    let mut next = previous;
    next.files.retain(|id, _| current.contains_key(id));
    for id in &ordered_ids {
        let stamp = current.get(id).expect("ordered file has metadata").clone();
        if next.files.get(id).is_some_and(|old| old.stamp == stamp) {
            continue;
        }
        match super::load_at(root, task_id, id)? {
            Some(record) => {
                next.files.insert(
                    id.clone(),
                    RecordMetadata {
                        stamp,
                        order: (record.updated_at_unix_ms, record.started_at_unix_ms),
                    },
                );
            }
            None => {
                next.files.remove(id);
            }
        }
    }
    // The durable lookup keeps the first directory entry on an ordering tie.
    let selected = ordered_ids
        .iter()
        .filter_map(|id| next.files.get(id).map(|item| (id, item.order)))
        .fold(None, |best, candidate| match best {
            Some((_, order)) if order >= candidate.1 => best,
            _ => Some(candidate),
        })
        .map(|(id, _)| id.clone());
    let mut indexes = indexes
        .lock()
        .map_err(|_| "execution record display index is unavailable".to_string())?;
    if !indexes.contains_key(&key) && indexes.len() >= MAX_INDEXES {
        indexes.clear();
    }
    indexes.insert(key, next);
    drop(indexes);
    selected
        .map(|id| super::load_at(root, task_id, &id))
        .transpose()
        .map(Option::flatten)
}

fn remove_index(key: &Key) {
    if let Some(indexes) = INDEXES.get()
        && let Ok(mut indexes) = indexes.lock()
    {
        indexes.remove(key);
    }
}

fn stamp(metadata: &fs::Metadata) -> Option<Stamp> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Some(Stamp {
            len: metadata.len(),
            modified: metadata.modified().ok()?,
            device: metadata.dev(),
            inode: metadata.ino(),
            changed_seconds: metadata.ctime(),
            changed_nanoseconds: metadata.ctime_nsec(),
        })
    }
    #[cfg(not(unix))]
    {
        let _ = metadata;
        None
    }
}

#[cfg(test)]
pub(super) fn latest_for_task_display_at_for_test(
    root: &Path,
    task_id: &str,
) -> Result<Option<ExecutionRecordV1>, String> {
    lookup_at(root, task_id)
}
