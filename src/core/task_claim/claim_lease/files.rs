use super::ClaimError;
use std::{
    fs::{self, File, OpenOptions},
    io::{Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

pub(super) fn lease_path(directory: &Path, project_uid: uuid::Uuid, task_uid: &str) -> PathBuf {
    let mut key = sha2::Sha256::new();
    use sha2::Digest;
    key.update(project_uid.as_bytes());
    key.update([0]);
    key.update(task_uid.as_bytes());
    directory.join(format!("{}.lock", hex(&key.finalize())))
}

pub(super) fn ensure_private_directory(state_root: &Path) -> Result<PathBuf, ClaimError> {
    if !state_root.is_absolute() {
        return Err(ClaimError::LocalStorage(
            "KOOLADE_HOME must resolve to an absolute path".into(),
        ));
    }
    fs::create_dir_all(state_root).map_err(local_storage)?;
    let root_metadata = fs::symlink_metadata(state_root).map_err(local_storage)?;
    if !root_metadata.is_dir() || root_metadata.file_type().is_symlink() {
        return Err(ClaimError::LocalStorage(
            "KOOLADE_HOME is not a trusted directory".into(),
        ));
    }
    let directory = state_root.join("task-fences");
    match fs::create_dir(&directory) {
        Ok(()) => set_private_directory_permissions(&directory)?,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(local_storage(error)),
    }
    let metadata = fs::symlink_metadata(&directory).map_err(local_storage)?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err(ClaimError::LocalStorage(
            "Task fence directory is not a trusted directory".into(),
        ));
    }
    validate_private_directory(&metadata)?;
    Ok(directory)
}

#[cfg(unix)]
fn set_private_directory_permissions(path: &Path) -> Result<(), ClaimError> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).map_err(local_storage)
}

#[cfg(not(unix))]
fn set_private_directory_permissions(_path: &Path) -> Result<(), ClaimError> {
    Ok(())
}

#[cfg(unix)]
pub(super) fn validate_private_directory(metadata: &fs::Metadata) -> Result<(), ClaimError> {
    use std::os::unix::fs::PermissionsExt;
    if metadata.permissions().mode() & 0o077 != 0 {
        return Err(ClaimError::LocalStorage(
            "Task fence directory permissions are not private".into(),
        ));
    }
    Ok(())
}

#[cfg(not(unix))]
pub(super) fn validate_private_directory(_metadata: &fs::Metadata) -> Result<(), ClaimError> {
    Ok(())
}

pub(super) fn open_lock_file(path: &Path, create: bool) -> Result<File, ClaimError> {
    let mut options = OpenOptions::new();
    options
        .read(true)
        .write(true)
        .create(create)
        .truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options
            .mode(0o600)
            .custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW);
    }
    let file = options.open(path).map_err(local_storage)?;
    let metadata = fs::symlink_metadata(path).map_err(local_storage)?;
    if !metadata.is_file() || metadata.file_type().is_symlink() {
        return Err(ClaimError::LocalStorage(
            "Task fence path is not a regular file".into(),
        ));
    }
    Ok(file)
}

#[cfg(unix)]
pub(super) fn same_file(left: &File, right: &File) -> std::io::Result<bool> {
    use std::os::unix::fs::MetadataExt;
    let left = left.metadata()?;
    let right = right.metadata()?;
    Ok(left.dev() == right.dev() && left.ino() == right.ino())
}

#[cfg(windows)]
pub(super) fn same_file(left: &File, right: &File) -> std::io::Result<bool> {
    let left = same_file::Handle::from_file(left.try_clone()?)?;
    let right = same_file::Handle::from_file(right.try_clone()?)?;
    Ok(left == right)
}

#[cfg(not(any(unix, windows)))]
pub(super) fn same_file(_left: &File, _right: &File) -> std::io::Result<bool> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "Task fence file identity is unsupported on this platform",
    ))
}

pub(super) fn write_token(file: &File, token: &str) -> Result<(), ClaimError> {
    let mut file = file;
    file.set_len(0).map_err(local_storage)?;
    file.seek(SeekFrom::Start(0)).map_err(local_storage)?;
    file.write_all(token.as_bytes()).map_err(local_storage)?;
    file.sync_all().map_err(local_storage)
}

pub(super) fn local_storage(error: std::io::Error) -> ClaimError {
    ClaimError::LocalStorage(error.to_string())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
