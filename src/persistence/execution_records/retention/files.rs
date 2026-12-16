use std::{fs, path::Path};

pub(super) fn journal_size(path: &Path) -> Result<u64, String> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(error) => return Err(error.to_string()),
    };
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err("execution retention journal is not a real directory".into());
    }
    let mut bytes = 0_u64;
    for entry in fs::read_dir(path).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        let metadata = fs::symlink_metadata(entry.path()).map_err(|error| error.to_string())?;
        if !metadata.is_file() || metadata.file_type().is_symlink() {
            return Err("execution retention journal entry is not a regular file".into());
        }
        bytes = bytes.saturating_add(metadata.len());
    }
    Ok(bytes)
}

pub(super) fn remove_completed(root: &Path, record: &super::CompletedRecord) -> Result<(), String> {
    let task_dir = root.join(&record.task_id);
    let journal = task_dir.join(format!("{}.events", record.execution_id));
    if journal.exists() {
        fs::remove_dir_all(journal).map_err(|error| error.to_string())?;
    }
    fs::remove_file(task_dir.join(format!("{}.json", record.execution_id)))
        .map_err(|error| error.to_string())
}
