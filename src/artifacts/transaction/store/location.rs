use fs2::FileExt;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

use crate::artifacts::planning_store::{PlanningStore, StoreError};

use super::{JOURNAL, LOCK};

pub(super) fn remove_journal(path: &Path) -> Result<(), StoreError> {
    std::fs::remove_file(path).map_err(|source| StoreError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    crate::artifacts::sync_parent_directory(path).map_err(|source| StoreError::Io {
        path: path.to_path_buf(),
        source,
    })
}

pub(super) fn transaction_root(_store: &PlanningStore) -> Result<PathBuf, StoreError> {
    // Transaction journals are operator-local recovery state, not planning
    // records. Keep their location stable whether the store is in a Git repo
    // or a plain directory so restarts never depend on Git availability.
    let root = crate::persistence::state_root().join("planning-transactions");
    if crate::persistence::is_inside_git_worktree(&root) {
        return Err(StoreError::InvalidPath(format!(
            "private transaction state must be outside Git worktrees: {}",
            root.display()
        )));
    }
    std::fs::create_dir_all(&root).map_err(|source| StoreError::Io {
        path: root.clone(),
        source,
    })?;
    Ok(root)
}

pub(super) fn store_identity(store: &PlanningStore) -> String {
    std::fs::canonicalize(&store.root)
        .unwrap_or_else(|_| store.root.clone())
        .to_string_lossy()
        .into_owned()
}

pub(super) fn journal_path(common: &Path, root: &str) -> PathBuf {
    common.join(format!(
        "{JOURNAL}-{:x}.json",
        Sha256::digest(root.as_bytes())
    ))
}

pub(super) fn acquire_lock(common: &Path, root: &str) -> Result<std::fs::File, StoreError> {
    let lock_path = common.join(format!("{LOCK}-{:x}.lock", Sha256::digest(root.as_bytes())));
    match std::fs::symlink_metadata(&lock_path) {
        Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_file() => {
            return Err(StoreError::InvalidPath(lock_path.display().to_string()));
        }
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(source) => {
            return Err(StoreError::Io {
                path: lock_path,
                source,
            });
        }
    }
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&lock_path)
        .map_err(|source| StoreError::Io {
            path: lock_path.clone(),
            source,
        })?;
    lock.lock().map_err(|source| StoreError::Io {
        path: lock_path,
        source,
    })?;
    Ok(lock)
}

pub(super) fn acquire_lock_timeout(
    common: &Path,
    root: &str,
    timeout: std::time::Duration,
) -> Result<std::fs::File, StoreError> {
    let lock_path = common.join(format!("{LOCK}-{:x}.lock", Sha256::digest(root.as_bytes())));
    match std::fs::symlink_metadata(&lock_path) {
        Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_file() => {
            return Err(StoreError::InvalidPath(lock_path.display().to_string()));
        }
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(source) => {
            return Err(StoreError::Io {
                path: lock_path,
                source,
            });
        }
    }
    let mut options = std::fs::OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT);
    }
    #[cfg(not(any(unix, windows)))]
    {
        return Err(StoreError::UnavailableStore(
            "timed planning store locks require safe no-follow file opens".into(),
        ));
    }
    let lock = options.open(&lock_path).map_err(|source| StoreError::Io {
        path: lock_path.clone(),
        source,
    })?;
    let metadata = lock.metadata().map_err(|source| StoreError::Io {
        path: lock_path.clone(),
        source,
    })?;
    if !metadata.is_file() || metadata.file_type().is_symlink() {
        return Err(StoreError::InvalidPath(lock_path.display().to_string()));
    }
    let start = std::time::Instant::now();
    loop {
        match lock.try_lock_exclusive() {
            Ok(()) => return Ok(lock),
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                if start.elapsed() >= timeout {
                    return Err(StoreError::UnavailableStore(
                        "planning store lock timed out".into(),
                    ));
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            Err(source) => {
                return Err(StoreError::Io {
                    path: lock_path,
                    source,
                });
            }
        }
    }
}
