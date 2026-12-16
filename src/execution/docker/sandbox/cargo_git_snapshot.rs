use std::path::Path;
#[cfg(any(target_os = "linux", all(test, unix)))]
use std::path::PathBuf;

use crate::execution::errors::{ExecutionError, ExecutionErrorKind};

#[cfg(any(target_os = "linux", all(test, unix)))]
mod head;
#[cfg(any(target_os = "linux", all(test, unix)))]
mod timestamps;

#[cfg(any(target_os = "linux", all(test, unix)))]
pub(super) fn resolved_head_source(
    workspace: &super::ValidatedWorkspace,
) -> Result<(String, Vec<String>), ExecutionError> {
    let resolved = head::resolve_head(workspace)?;
    Ok((resolved.commit, resolved.source))
}

/// App-owned, minimal Git metadata used only by application-assigned Cargo runs.
/// The execution-bound private parent stays inaccessible on the host; the
/// mounted child is readable by the container's non-root identity and contains
/// only an index, detached HEAD identity, and empty Git directory scaffolding.
pub(crate) struct CargoGitSnapshot {
    #[cfg(any(target_os = "linux", all(test, unix)))]
    root: PathBuf,
    #[cfg(any(target_os = "linux", all(test, unix)))]
    git: PathBuf,
}

impl CargoGitSnapshot {
    #[cfg(any(target_os = "linux", all(test, unix)))]
    pub(crate) fn plan(staging_root: &Path, execution_id: &str) -> Result<Self, ExecutionError> {
        validate_execution_id(execution_id)?;
        validate_root(staging_root)?;
        let root = staging_root.join("cargo-git-index").join(execution_id);
        match std::fs::symlink_metadata(&root) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            _ => return Err(denied("Cargo Git metadata staging already exists")),
        }
        Ok(Self {
            git: root.join("git"),
            root,
        })
    }

    #[cfg(any(target_os = "linux", all(test, unix)))]
    pub(crate) fn populate(
        &self,
        staging_root: &Path,
        workspace: &super::ValidatedWorkspace,
    ) -> Result<String, ExecutionError> {
        #[cfg(unix)]
        use std::os::unix::fs::DirBuilderExt;
        use std::{fs, io::Read};

        workspace.revalidate()?;
        validate_root(staging_root)?;
        let parent = staging_root.join("cargo-git-index");
        let mut parent_builder = fs::DirBuilder::new();
        #[cfg(unix)]
        parent_builder.mode(0o700);
        match parent_builder.create(&parent) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                validate_private_directory(&parent)?;
            }
            Err(_) => return Err(denied("Cargo Git metadata staging is unavailable")),
        }
        let private = &self.root;
        let mut private_builder = fs::DirBuilder::new();
        #[cfg(unix)]
        private_builder.mode(0o700);
        private_builder
            .create(private)
            .map_err(|_| denied("Cargo Git metadata staging is unavailable"))?;
        validate_private_directory(private)?;
        let git = &self.git;
        create_readable_directory(git)?;
        for relative in ["objects", "refs", "refs/heads", "refs/tags"] {
            create_readable_directory(&git.join(relative))?;
        }

        let head = head::resolve_head(workspace)?.commit;
        let source = workspace.open_git_file_pinned(&["index"])?;
        let opened = source
            .metadata()
            .map_err(|_| denied("Task clone Git index is unavailable"))?;
        if !opened.is_file() || opened.len() > 64 * 1024 * 1024 {
            return Err(denied("Task clone Git index is unsafe or too large"));
        }
        let mut bytes = Vec::with_capacity(opened.len() as usize);
        source
            .take(64 * 1024 * 1024 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| denied("Task clone Git index could not be staged"))?;
        if bytes.len() > 64 * 1024 * 1024 {
            return Err(denied("Task clone Git index is unsafe or too large"));
        }
        #[cfg(unix)]
        let current_index = workspace.open_git_file_pinned(&["index"])?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let current = current_index
                .metadata()
                .map_err(|_| denied("Task clone Git index is unavailable"))?;
            if current.dev() != opened.dev() || current.ino() != opened.ino() {
                return Err(denied("Task clone Git index changed during staging"));
            }
        }
        if head::resolve_head(workspace)?.commit != head {
            return Err(denied("Task clone build identity changed during staging"));
        }
        workspace.revalidate()?;
        let head_bytes = format!("{head}\n").into_bytes();
        write_snapshot_file(git, "index", &bytes)?;
        write_snapshot_file(git, "HEAD", &head_bytes)?;
        // Cargo's build-script fingerprint watches these paths. Give the
        // private, app-created snapshot a deterministic timestamp so a fresh
        // execution does not invalidate an otherwise exact artifact hit.
        write_snapshot_file(git, "packed-refs", b"")?;
        timestamps::normalize_snapshot_times(&self.root)?;
        let mut identity = sha2::Sha256::new();
        use sha2::Digest;
        identity.update(b"koolade-cargo-git-snapshot-v1\0");
        for (name, staged) in [
            ("HEAD", head_bytes.as_slice()),
            ("index", bytes.as_slice()),
            ("packed-refs", b"".as_slice()),
        ] {
            identity.update((name.len() as u64).to_be_bytes());
            identity.update(name.as_bytes());
            identity.update((staged.len() as u64).to_be_bytes());
            identity.update(staged);
        }
        sync_directory(git)?;
        sync_directory(private)?;
        sync_directory(&parent)?;
        sync_directory(staging_root)?;
        Ok(format!("v1:{:x}", identity.finalize()))
    }

    #[cfg(any(target_os = "linux", all(test, unix)))]
    pub(crate) fn git_path(&self) -> PathBuf {
        self.git.clone()
    }

    pub(crate) fn cleanup(staging_root: &Path, execution_id: &str) -> Result<(), ExecutionError> {
        use std::fs;
        validate_execution_id(execution_id)?;
        validate_root(staging_root)?;
        let parent = staging_root.join("cargo-git-index");
        match fs::symlink_metadata(&parent) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(_) => return Err(denied("Cargo Git metadata staging is unavailable")),
            Ok(_) => validate_private_directory(&parent)?,
        }
        let root = parent.join(execution_id);
        match fs::symlink_metadata(&root) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(_) => return Err(denied("Cargo Git metadata staging is unavailable")),
            Ok(metadata) if !metadata.is_dir() || metadata.file_type().is_symlink() => {
                return Err(denied("Cargo Git metadata staging is unsafe"));
            }
            Ok(_) => {}
        }
        validate_private_directory(&root)?;
        // This exact execution path is private and the caller has confirmed
        // the container is gone. remove_dir_all does not follow child links,
        // and also clears interrupted partial staging.
        fs::remove_dir_all(root).map_err(|_| denied("Cargo Git metadata cleanup failed"))?;
        Ok(())
    }
}

fn validate_execution_id(execution_id: &str) -> Result<(), ExecutionError> {
    let parsed = uuid::Uuid::parse_str(execution_id)
        .map_err(|_| denied("Cargo Git metadata staging identity is invalid"))?;
    if parsed.hyphenated().to_string() != execution_id {
        return Err(denied("Cargo Git metadata staging identity is invalid"));
    }
    Ok(())
}

#[cfg(any(target_os = "linux", all(test, unix)))]
fn write_snapshot_file(directory: &Path, name: &str, bytes: &[u8]) -> Result<(), ExecutionError> {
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
        // SAFETY: `file` is the O_EXCL/O_NOFOLLOW descriptor for a newly
        // created file inside the execution's mode-0700 staging directory.
        if unsafe { libc::fchmod(std::os::fd::AsRawFd::as_raw_fd(&file), 0o444) } != 0 {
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
fn sync_directory(path: &Path) -> Result<(), ExecutionError> {
    std::fs::File::open(path)
        .and_then(|file| file.sync_all())
        .map_err(|_| denied("Cargo Git metadata staging is unavailable"))
}

fn validate_private_directory(path: &Path) -> Result<(), ExecutionError> {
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
fn create_readable_directory(path: &Path) -> Result<(), ExecutionError> {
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

pub(super) fn validate_root(path: &Path) -> Result<(), ExecutionError> {
    let metadata = std::fs::symlink_metadata(path)
        .map_err(|_| denied("Private-file staging directory is unavailable"))?;
    let canonical = path
        .canonicalize()
        .map_err(|_| denied("Private-file staging directory is unavailable"))?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() || canonical != path {
        return Err(denied("Private-file staging directory is unsafe"));
    }
    Ok(())
}

fn denied(message: &str) -> ExecutionError {
    ExecutionError::new(ExecutionErrorKind::PolicyDenied, message, false)
}
