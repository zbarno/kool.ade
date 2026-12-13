use std::{fs, path::Path};

use fs2::FileExt;

use super::{is_canonical_uuid, open_regular_file};

pub(super) fn try_candidate_task_lock(
    root: &Path,
    task_id: &str,
) -> Result<Option<fs::File>, String> {
    if !is_canonical_uuid(task_id) {
        return Err("execution retention task identity is invalid".into());
    }
    let task_lock = root.join(task_id).join("task.lock");
    let Some(file) = open_regular_file(&task_lock, true)? else {
        return Ok(None);
    };
    match file.try_lock_exclusive() {
        Ok(()) => Ok(Some(file)),
        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => Ok(None),
        Err(error) => Err(error.to_string()),
    }
}

#[cfg(unix)]
pub(super) fn validate_held_task_lock(
    root: &Path,
    guard: &super::super::ExecutionTaskLock,
) -> Result<(), String> {
    let task_id = guard.task_id();
    let lock = guard.file();
    if !is_canonical_uuid(task_id)
        || !lock
            .metadata()
            .map_err(|error| error.to_string())?
            .is_file()
    {
        return Err("execution retention held task lock is invalid".into());
    }
    let path = root.join(task_id).join("task.lock");
    let metadata = fs::symlink_metadata(&path).map_err(|error| error.to_string())?;
    if !metadata.is_file() || metadata.file_type().is_symlink() {
        return Err("execution retention task lock is not a regular file".into());
    }
    use std::os::unix::fs::MetadataExt;
    let held = lock.metadata().map_err(|error| error.to_string())?;
    if held.dev() != metadata.dev() || held.ino() != metadata.ino() {
        return Err("execution retention held task lock does not match task".into());
    }
    match lock.try_lock_exclusive() {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
            return Err("execution retention held task lock is not owned by caller".into());
        }
        Err(error) => return Err(error.to_string()),
    }
    Ok(())
}
