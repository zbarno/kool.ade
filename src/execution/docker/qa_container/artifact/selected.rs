use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{Read, Seek, SeekFrom},
    path::{Component, Path},
};

use sha2::{Digest, Sha256};

use super::QaContainerUpload;
use crate::execution::errors::ExecutionError;

mod stream;
use stream::{VerifiedInput, append_file};

/// Capture exactly the approved build artifact paths and verify each against
/// its persisted build receipt. Unlisted workspace files never enter the tar.
pub fn snapshot_selected_files(
    source_root: &Path,
    selected_paths: &[String],
    expected_hashes: &BTreeMap<String, String>,
    maximum_bytes: usize,
) -> Result<(QaContainerUpload, String), ExecutionError> {
    snapshot_selected_files_with_elf_limit(
        source_root,
        selected_paths,
        expected_hashes,
        maximum_bytes,
        maximum_bytes,
    )
}

/// Stage one eligible Linux desktop ELF under the separate INPUT budget.
/// Report and screenshot OUTPUT quotas are independent and unchanged.
pub fn snapshot_selected_files_with_elf_limit(
    source_root: &Path,
    selected_paths: &[String],
    expected_hashes: &BTreeMap<String, String>,
    maximum_bytes: usize,
    elf_maximum_bytes: usize,
) -> Result<(QaContainerUpload, String), ExecutionError> {
    let denied = |message| {
        ExecutionError::new(
            crate::execution::errors::ExecutionErrorKind::PolicyDenied,
            message,
            false,
        )
    };
    if selected_paths.is_empty()
        || selected_paths.len() > 128
        || maximum_bytes == 0
        || selected_paths
            .iter()
            .any(|path| validate_path(path).is_err())
        || selected_paths.iter().collect::<BTreeSet<_>>().len() != selected_paths.len()
        || expected_hashes.len() != selected_paths.len()
        || selected_paths
            .iter()
            .any(|path| !expected_hashes.contains_key(path))
    {
        return Err(denied("Runtime QA artifact allowlist is invalid"));
    }
    let source_meta = fs::symlink_metadata(source_root)
        .map_err(|_| denied("Runtime QA artifact root cannot be inspected"))?;
    if !source_meta.is_dir() || source_meta.file_type().is_symlink() {
        return Err(denied("Runtime QA artifact root must be a real directory"));
    }
    let root = source_root
        .canonicalize()
        .map_err(|_| denied("Runtime QA artifact root cannot be resolved"))?;

    let mut files = Vec::with_capacity(selected_paths.len());
    let mut directories = BTreeSet::new();
    let mut total = 0usize;
    for relative in selected_paths {
        let components = Path::new(relative)
            .components()
            .filter_map(|component| match component {
                Component::Normal(part) => part.to_str(),
                _ => None,
            })
            .collect::<Vec<_>>();
        let mut current = root.clone();
        let mut parents = Vec::new();
        for part in &components[..components.len() - 1] {
            current.push(part);
            parents.push(current.strip_prefix(&root).unwrap().to_path_buf());
            let metadata = fs::symlink_metadata(&current)
                .map_err(|_| denied("Runtime QA artifact parent directory is unavailable"))?;
            if metadata.file_type().is_symlink() || !metadata.is_dir() {
                return Err(denied(
                    "Runtime QA artifact path traverses an unsafe directory",
                ));
            }
        }
        current.push(components.last().copied().unwrap_or_default());
        let metadata = fs::symlink_metadata(&current)
            .map_err(|_| denied("Approved runtime QA artifact is missing"))?;
        if metadata.file_type().is_symlink() || !metadata.is_file() {
            return Err(denied("Approved runtime QA artifact is not a regular file"));
        }
        let mut file = fs::OpenOptions::new()
            .read(true)
            .custom_flags_no_follow()
            .open(&current)
            .map_err(|_| denied("Approved runtime QA artifact cannot be opened"))?;
        let opened = file
            .metadata()
            .map_err(|_| denied("Approved runtime QA artifact metadata is unavailable"))?;
        if !opened.is_file() || opened.len() != metadata.len() {
            return Err(denied(
                "Approved runtime QA artifact changed during capture",
            ));
        }
        let input_limit = if selected_paths.len() == 1 {
            maximum_bytes.max(elf_maximum_bytes)
        } else {
            maximum_bytes
        };
        if opened.len() > input_limit as u64 {
            return Err(denied(
                "Approved runtime QA artifacts exceed their byte bound",
            ));
        }
        let mut prefix = [0u8; 4];
        let prefix_len = file
            .read(&mut prefix)
            .map_err(|_| denied("Approved runtime QA artifact cannot be captured"))?;
        let is_elf = prefix_len == prefix.len() && prefix == *b"\x7fELF";
        let file_limit = if selected_paths.len() == 1 && is_elf {
            elf_maximum_bytes
        } else {
            maximum_bytes
        };
        if opened.len() > file_limit as u64 {
            return Err(denied(
                "Approved runtime QA artifacts exceed their byte bound",
            ));
        }
        let size = opened.len();
        file.seek(SeekFrom::Start(0))
            .map_err(|_| denied("Approved runtime QA artifact cannot be captured"))?;
        // Only path metadata is retained here. File bytes flow once, directly into tar.
        for parent in parents {
            directories.insert(parent);
        }
        total = total.saturating_add(size as usize);
        if total > file_limit {
            return Err(denied(
                "Approved runtime QA artifacts exceed their byte bound",
            ));
        }
        files.push(VerifiedInput {
            path: relative.clone(),
            file,
            opened_len: size,
            expected_hash: expected_hashes[relative].clone(),
            executable: executable(&metadata),
            is_elf,
        });
    }

    let mut digest = Sha256::new();
    let mut archive = Vec::new();
    {
        let mut tar = tar::Builder::new(&mut archive);
        for directory in directories {
            let name = format!("{}/", directory.to_string_lossy().replace('\\', "/"));
            digest.update(name.as_bytes());
            digest.update([0]);
            let mut header = tar::Header::new_gnu();
            header.set_entry_type(tar::EntryType::Directory);
            header.set_size(0);
            // BusyBox can apply a directory mode before extracting its children.
            header.set_mode(0o755);
            header.set_cksum();
            tar.append_data(&mut header, name, std::io::empty())
                .map_err(|_| denied("Runtime QA directory snapshot cannot be encoded"))?;
        }
        files.sort_by(|left, right| left.path.cmp(&right.path));
        for input in files {
            append_file(&mut tar, input, &mut digest, &denied)?;
        }
        tar.finish()
            .map_err(|_| denied("Runtime QA artifact snapshot cannot be finalized"))?;
    }
    Ok((
        QaContainerUpload {
            target: "/workspace".into(),
            archive,
        },
        format!("{:x}", digest.finalize()),
    ))
}

trait NoFollowOpenOptions {
    fn custom_flags_no_follow(&mut self) -> &mut Self;
}

#[cfg(unix)]
impl NoFollowOpenOptions for fs::OpenOptions {
    fn custom_flags_no_follow(&mut self) -> &mut Self {
        use std::os::unix::fs::OpenOptionsExt;
        self.custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
    }
}

#[cfg(not(unix))]
impl NoFollowOpenOptions for fs::OpenOptions {
    fn custom_flags_no_follow(&mut self) -> &mut Self {
        self
    }
}

fn validate_path(value: &str) -> Result<(), ()> {
    let path = Path::new(value);
    if value.is_empty()
        || value.len() > 1024
        || value.contains('\\')
        || path.is_absolute()
        || path
            .components()
            .any(|part| !matches!(part, Component::Normal(_)))
        || path
            .components()
            .any(|part| matches!(part, Component::Normal(name) if name == ".git"))
    {
        return Err(());
    }
    Ok(())
}

#[cfg(unix)]
fn executable(metadata: &fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    metadata.permissions().mode() & 0o111 != 0
}
#[cfg(not(unix))]
fn executable(_: &fs::Metadata) -> bool {
    false
}

#[cfg(test)]
mod tests;
