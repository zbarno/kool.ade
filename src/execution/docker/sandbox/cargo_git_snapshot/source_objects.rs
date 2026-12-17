use std::{
    collections::BTreeSet,
    fs::{self, File, OpenOptions},
    io::Read,
    os::fd::AsRawFd,
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};

use crate::execution::errors::ExecutionError;

use super::{super::ValidatedWorkspace, denied};

const MAX_SOURCE_OBJECT_BYTES: u64 = 512 * 1024 * 1024;
const MAX_OBJECT_FILES: usize = 100_000;

pub(super) fn copy_object_store(
    workspace: &ValidatedWorkspace,
    destination: &Path,
    object_id_len: usize,
) -> Result<(), ExecutionError> {
    let mut total_bytes = 0_u64;
    let mut copied_files = 0_usize;
    let root = workspace.open_git_directory_pinned(&["objects"])?;
    for name in directory_names(&root)? {
        if name == "info" {
            let _ = workspace.open_git_directory_pinned(&["objects", "info"])?;
            continue;
        }
        if name == "pack" {
            copy_pack_directory(
                workspace,
                destination,
                object_id_len,
                &mut total_bytes,
                &mut copied_files,
            )?;
            continue;
        }
        if !is_hex(&name, 2) {
            return Err(denied("Task clone Git object directory is malformed"));
        }
        let fanout = workspace.open_git_directory_pinned(&["objects", &name])?;
        let fanout_destination = destination.join(&name);
        fs::create_dir(&fanout_destination)
            .map_err(|_| denied("Git inspection staging is unavailable"))?;
        set_directory_mode(&fanout_destination)?;
        for file in directory_names(&fanout)? {
            if !is_hex(&file, object_id_len.saturating_sub(2)) {
                return Err(denied("Task clone Git loose object name is malformed"));
            }
            copy_pinned_file(
                workspace,
                &["objects", &name, &file],
                &fanout_destination.join(&file),
                &mut total_bytes,
                &mut copied_files,
            )?;
        }
    }
    Ok(())
}

fn copy_pack_directory(
    workspace: &ValidatedWorkspace,
    destination: &Path,
    object_id_len: usize,
    total_bytes: &mut u64,
    copied_files: &mut usize,
) -> Result<(), ExecutionError> {
    let mut packs = BTreeSet::new();
    let mut indexes = BTreeSet::new();
    for file in directory_names(&workspace.open_git_directory_pinned(&["objects", "pack"])?)? {
        if !file.ends_with(".pack") && !file.ends_with(".idx") {
            continue;
        }
        validate_pack_filename(&file, object_id_len)?;
        let (stem, extension) = file
            .rsplit_once('.')
            .ok_or_else(|| denied("Task clone Git pack name is invalid"))?;
        if extension == "pack" {
            packs.insert(stem.to_owned());
        } else {
            indexes.insert(stem.to_owned());
        }
        copy_pinned_file(
            workspace,
            &["objects", "pack", &file],
            &destination.join("pack").join(&file),
            total_bytes,
            copied_files,
        )?;
    }
    if packs != indexes {
        return Err(denied("Task clone Git pack index is missing"));
    }
    Ok(())
}

fn copy_pinned_file(
    workspace: &ValidatedWorkspace,
    source_parts: &[&str],
    destination: &Path,
    total_bytes: &mut u64,
    copied_files: &mut usize,
) -> Result<(), ExecutionError> {
    if *copied_files >= MAX_OBJECT_FILES {
        return Err(denied(
            "Task clone Git object store exceeds the staging limit",
        ));
    }
    let source = workspace.open_git_file_pinned(source_parts)?;
    let metadata = source
        .metadata()
        .map_err(|_| denied("Task clone Git object is unavailable"))?;
    let size = metadata.len();
    *total_bytes = total_bytes
        .checked_add(size)
        .ok_or_else(|| denied("Task clone Git object store exceeds the staging limit"))?;
    if *total_bytes > MAX_SOURCE_OBJECT_BYTES {
        return Err(denied(
            "Task clone Git object store exceeds the staging limit",
        ));
    }
    let mut target = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW)
        .open(destination)
        .map_err(|_| denied("Git inspection staging is unavailable"))?;
    let copied = std::io::copy(&mut source.take(size.saturating_add(1)), &mut target)
        .map_err(|_| denied("Task clone Git object could not be copied"))?;
    if copied != size {
        return Err(denied("Task clone Git object changed during staging"));
    }
    target
        .set_permissions(fs::Permissions::from_mode(0o444))
        .map_err(|_| denied("Git inspection staging permissions could not be set"))?;
    *copied_files += 1;
    Ok(())
}

fn directory_names(directory: &File) -> Result<Vec<String>, ExecutionError> {
    let path = PathBuf::from(format!("/proc/self/fd/{}", directory.as_raw_fd()));
    let mut names = Vec::new();
    for entry in
        fs::read_dir(path).map_err(|_| denied("Task clone Git object directory is unavailable"))?
    {
        if names.len() >= MAX_OBJECT_FILES {
            return Err(denied(
                "Task clone Git object store exceeds the staging limit",
            ));
        }
        names.push(
            entry
                .map_err(|_| denied("Task clone Git object directory is unavailable"))?
                .file_name()
                .into_string()
                .map_err(|_| denied("Task clone Git object name is invalid"))?,
        );
    }
    Ok(names)
}

fn validate_pack_filename(name: &str, object_id_len: usize) -> Result<(), ExecutionError> {
    let (stem, extension) = name
        .rsplit_once('.')
        .ok_or_else(|| denied("Task clone Git pack name is invalid"))?;
    let hash = stem
        .strip_prefix("pack-")
        .ok_or_else(|| denied("Task clone Git pack name is invalid"))?;
    if hash.len() != object_id_len
        || !is_hex(hash, object_id_len)
        || !matches!(extension, "pack" | "idx")
    {
        return Err(denied("Task clone Git pack name is invalid"));
    }
    Ok(())
}

fn is_hex(value: &str, length: usize) -> bool {
    value.len() == length && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

pub(super) fn valid_object_id(value: &str, length: usize) -> bool {
    matches!(length, 40 | 64) && is_hex(value, length)
}

pub(super) fn set_directory_mode(path: &Path) -> Result<(), ExecutionError> {
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))
        .map_err(|_| denied("Git inspection staging permissions could not be set"))
}
