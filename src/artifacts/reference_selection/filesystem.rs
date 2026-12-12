use super::{MAX_IMPORTED_REFERENCE_BYTES, PlanningStore};
#[cfg(unix)]
use std::io::Read;
#[cfg(unix)]
use std::{
    ffi::CString,
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::ffi::OsStrExt,
    },
};

pub(super) fn validate_import_path(path: &str) -> Result<std::path::PathBuf, String> {
    let relative = std::path::Path::new(path);
    if !relative.starts_with(crate::artifacts::planning_store::paths::IMPORTS)
        || relative.components().count() != 3
        || relative
            .components()
            .any(|part| !matches!(part, std::path::Component::Normal(_)))
        || !crate::artifacts::imports_io::is_textual_import_name(
            relative
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or_default(),
        )
    {
        return Err("Select one exact text file under planning/imports".into());
    }
    Ok(relative.to_path_buf())
}

pub(super) fn read_bounded_import(store: &PlanningStore, path: &str) -> Result<Vec<u8>, String> {
    let relative = validate_import_path(path)?;
    read_bounded_relative(
        store,
        relative.to_str().ok_or("Selected import is unavailable")?,
        MAX_IMPORTED_REFERENCE_BYTES,
    )
}

#[cfg(unix)]
pub(super) fn read_bounded_relative(
    store: &PlanningStore,
    path: &str,
    limit: usize,
) -> Result<Vec<u8>, String> {
    let relative = std::path::Path::new(path);
    if relative.as_os_str().is_empty()
        || relative.is_absolute()
        || relative
            .components()
            .any(|part| !matches!(part, std::path::Component::Normal(_)))
    {
        return Err("Selected file path is invalid".into());
    }
    store
        .validate_root()
        .map_err(|_| "Selected import is unavailable".to_owned())?;
    let root = CString::new(store.root.as_os_str().as_bytes())
        .map_err(|_| "Selected import is unavailable".to_owned())?;
    // Open every component relative to the already-open directory. This avoids
    // a path swap between symlink validation and the final bounded read.
    let root_fd = unsafe {
        libc::open(
            root.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC | libc::O_NOFOLLOW,
        )
    };
    if root_fd < 0 {
        return Err("Selected import is unavailable".into());
    }
    let mut directory = unsafe { std::fs::File::from_raw_fd(root_fd) };
    let components = relative
        .components()
        .filter_map(|component| match component {
            std::path::Component::Normal(name) => Some(name),
            _ => None,
        })
        .collect::<Vec<_>>();
    for component in &components[..components.len() - 1] {
        let name = CString::new(component.as_bytes())
            .map_err(|_| "Selected import is unavailable".to_owned())?;
        let fd = unsafe {
            libc::openat(
                directory.as_raw_fd(),
                name.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC | libc::O_NOFOLLOW,
            )
        };
        if fd < 0 {
            return Err("Selected import is unavailable".into());
        }
        directory = unsafe { std::fs::File::from_raw_fd(fd) };
    }
    let file_name = CString::new(
        components
            .last()
            .expect("validated import has a filename")
            .as_bytes(),
    )
    .map_err(|_| "Selected import is unavailable".to_owned())?;
    let fd = unsafe {
        libc::openat(
            directory.as_raw_fd(),
            file_name.as_ptr(),
            libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK,
        )
    };
    if fd < 0 {
        return Err("Selected import is unavailable".into());
    }
    let file = unsafe { std::fs::File::from_raw_fd(fd) };
    let metadata = file
        .metadata()
        .map_err(|_| "Selected import is unavailable".to_owned())?;
    if !metadata.file_type().is_file() {
        return Err("Selected file is not a regular file".into());
    }
    if metadata.len() > limit as u64 {
        return Err(if limit == MAX_IMPORTED_REFERENCE_BYTES {
            "Selected import exceeds the 256 KiB Planner reference limit".into()
        } else {
            "Selected file exceeds its byte limit".into()
        });
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    file.take((limit + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| "Selected import could not be read".to_owned())?;
    if bytes.len() > limit {
        return Err(if limit == MAX_IMPORTED_REFERENCE_BYTES {
            "Selected import exceeds the 256 KiB Planner reference limit".into()
        } else {
            "Selected file exceeds its byte limit".into()
        });
    }
    Ok(bytes)
}

#[cfg(not(unix))]
pub(super) fn read_bounded_relative(
    _store: &PlanningStore,
    _path: &str,
    _limit: usize,
) -> Result<Vec<u8>, String> {
    Err("Private Planner references are supported only on Linux hosts with a supported local runtime".into())
}
