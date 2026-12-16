use std::path::Path;

use crate::execution::errors::ExecutionError;

use super::denied;

#[cfg(any(target_os = "linux", all(test, unix)))]
pub(super) fn read_index_bytes(file: std::fs::File) -> Result<Vec<u8>, ExecutionError> {
    use std::io::Read;
    let mut bytes = Vec::new();
    file.take(64 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| denied("Task clone Git index could not be read"))?;
    if bytes.len() > 64 * 1024 * 1024 {
        return Err(denied("Task clone Git index is unsafe or too large"));
    }
    Ok(bytes)
}

#[cfg(any(target_os = "linux", all(test, unix)))]
pub(super) fn write_branch_ref(
    git: &Path,
    branch: &str,
    bytes: &[u8],
) -> Result<(), ExecutionError> {
    let mut directory = git.join("refs/heads");
    let components = branch.split('/').collect::<Vec<_>>();
    for component in &components[..components.len().saturating_sub(1)] {
        directory.push(component);
        create_readable_directory_if_missing(&directory)?;
    }
    let leaf = components
        .last()
        .ok_or_else(|| denied("Task clone Git branch is invalid"))?;
    write_snapshot_file(&directory, leaf, bytes)
}

#[cfg(any(target_os = "linux", all(test, unix)))]
fn create_readable_directory_if_missing(path: &Path) -> Result<(), ExecutionError> {
    match std::fs::create_dir(path) {
        Ok(()) => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
                    .map_err(|_| denied("Git inspection staging is unavailable"))?;
            }
            Ok(())
        }
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            validate_readable_directory(path)
        }
        Err(_) => Err(denied("Git inspection staging is unavailable")),
    }
}

#[cfg(any(target_os = "linux", all(test, unix)))]
fn validate_readable_directory(path: &Path) -> Result<(), ExecutionError> {
    let metadata = std::fs::symlink_metadata(path)
        .map_err(|_| denied("Git inspection staging is unavailable"))?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err(denied("Git inspection staging is unsafe"));
    }
    Ok(())
}

#[cfg(any(target_os = "linux", all(test, unix)))]
pub(super) fn write_snapshot_file(
    directory: &Path,
    name: &str,
    bytes: &[u8],
) -> Result<(), ExecutionError> {
    use std::io::Write;
    #[cfg(unix)]
    use std::os::unix::fs::OpenOptionsExt;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    options
        .mode(0o444)
        .custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW);
    let mut file = options
        .open(directory.join(name))
        .map_err(|_| denied("Cargo Git metadata staging is unavailable"))?;
    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd;
        // SAFETY: `file` is the O_EXCL/O_NOFOLLOW descriptor for a newly
        // created file inside the execution's mode-0700 staging directory.
        if unsafe { libc::fchmod(file.as_raw_fd(), 0o444) } != 0 {
            return Err(denied(
                "Cargo Git metadata staging permissions could not be set",
            ));
        }
    }
    file.write_all(bytes)
        .map_err(|_| denied("Cargo Git metadata staging is unavailable"))?;
    file.sync_all()
        .map_err(|_| denied("Cargo Git metadata staging is unavailable"))?;
    Ok(())
}

#[cfg(any(target_os = "linux", all(test, unix)))]
pub(super) fn sync_directory(path: &Path) -> Result<(), ExecutionError> {
    std::fs::File::open(path)
        .and_then(|file| file.sync_all())
        .map_err(|_| denied("Cargo Git metadata staging is unavailable"))
}

pub(super) fn validate_private_directory(path: &Path) -> Result<(), ExecutionError> {
    let metadata = std::fs::symlink_metadata(path)
        .map_err(|_| denied("Cargo Git metadata staging is unavailable"))?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err(denied("Cargo Git metadata staging is unsafe"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o777 != 0o700 {
            return Err(denied("Cargo Git metadata staging is not private"));
        }
    }
    Ok(())
}

#[cfg(any(target_os = "linux", all(test, unix)))]
pub(super) fn create_readable_directory(path: &Path) -> Result<(), ExecutionError> {
    #[cfg(unix)]
    use std::os::{
        fd::AsRawFd,
        unix::fs::{DirBuilderExt, OpenOptionsExt},
    };
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    builder.mode(0o755);
    builder
        .create(path)
        .map_err(|_| denied("Cargo Git metadata staging is unavailable"))?;
    #[cfg(unix)]
    {
        let directory = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_DIRECTORY)
            .open(path)
            .map_err(|_| denied("Cargo Git metadata staging is unavailable"))?;
        // SAFETY: `directory` is an O_NOFOLLOW descriptor for the new child
        // created beneath the private execution staging directory.
        if unsafe { libc::fchmod(directory.as_raw_fd(), 0o755) } != 0 {
            return Err(denied(
                "Cargo Git metadata staging permissions could not be set",
            ));
        }
    }
    Ok(())
}
