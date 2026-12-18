use std::path::Path;
#[cfg(any(target_os = "linux", all(test, unix)))]
use std::path::PathBuf;

use crate::execution::errors::{ExecutionError, ExecutionErrorKind};

#[cfg(any(target_os = "linux", all(test, unix)))]
mod git_process;
#[cfg(any(target_os = "linux", all(test, unix)))]
mod head;
#[cfg(any(target_os = "linux", all(test, unix)))]
mod index_normalization;
#[cfg(any(target_os = "linux", all(test, unix)))]
mod inspection;
mod snapshot_fs;
#[cfg(any(target_os = "linux", all(test, unix)))]
mod source_objects;
#[cfg(any(target_os = "linux", all(test, unix)))]
mod timestamps;

#[cfg(any(target_os = "linux", all(test, unix)))]
pub(super) fn resolved_head_source(
    workspace: &super::ValidatedWorkspace,
) -> Result<(String, Vec<String>), ExecutionError> {
    let resolved = head::resolve_head(workspace)?;
    Ok((resolved.commit, resolved.source))
}

/// App-owned Git metadata for application-assigned commands that need it.
/// The execution-bound private parent stays inaccessible on the host; the
/// mounted child is readable by the container's non-root identity. Cargo runs
/// receive its index identity; inspection runs receive a bounded sanitized
/// object pack and only the assigned branch reference.
pub(crate) struct CargoGitSnapshot {
    #[cfg(any(target_os = "linux", all(test, unix)))]
    root: PathBuf,
    #[cfg(any(target_os = "linux", all(test, unix)))]
    git: PathBuf,
    inspection: bool,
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
            inspection: false,
        })
    }

    #[cfg(any(target_os = "linux", all(test, unix)))]
    pub(crate) fn plan_inspection(
        staging_root: &Path,
        execution_id: &str,
    ) -> Result<Self, ExecutionError> {
        let mut snapshot = Self::plan(staging_root, execution_id)?;
        snapshot.inspection = true;
        Ok(snapshot)
    }

    #[cfg(any(target_os = "linux", all(test, unix)))]
    pub(crate) fn populate(
        &self,
        staging_root: &Path,
        workspace: &super::ValidatedWorkspace,
    ) -> Result<String, ExecutionError> {
        let result = self.populate_inner(staging_root, workspace);
        if result.is_err()
            && let Some(execution_id) = self.root.file_name().and_then(|name| name.to_str())
        {
            let _ = Self::cleanup(staging_root, execution_id);
        }
        result
    }

    #[cfg(any(target_os = "linux", all(test, unix)))]
    fn populate_inner(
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
                snapshot_fs::validate_private_directory(&parent)?;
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
        snapshot_fs::validate_private_directory(private)?;
        let git = &self.git;
        snapshot_fs::create_readable_directory(git)?;
        for relative in ["objects", "refs", "refs/heads", "refs/tags"] {
            snapshot_fs::create_readable_directory(&git.join(relative))?;
        }

        let resolved_head = head::resolve_head(workspace)?;
        let head = resolved_head.commit.clone();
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
        let valid_sha1_head = head.len() == 40 && head.bytes().all(|byte| byte.is_ascii_hexdigit());
        let staged_index = if self.inspection || !valid_sha1_head {
            bytes.clone()
        } else {
            index_normalization::normalize_v2(&bytes).unwrap_or_else(|| bytes.clone())
        };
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
        let current_head = head::resolve_head(workspace)?;
        if current_head.commit != resolved_head.commit
            || current_head.branch != resolved_head.branch
            || current_head.source != resolved_head.source
        {
            return Err(denied("Task clone build identity changed during staging"));
        }
        workspace.revalidate()?;
        let head_bytes = format!("{head}\n").into_bytes();
        snapshot_fs::write_snapshot_file(git, "index", &staged_index)?;
        let staged_head = match (&self.inspection, &resolved_head.branch) {
            (true, Some(branch)) => format!("ref: refs/heads/{branch}\n").into_bytes(),
            _ => head_bytes.clone(),
        };
        if self.inspection {
            match &resolved_head.branch {
                Some(branch) => {
                    snapshot_fs::write_snapshot_file(git, "HEAD", &staged_head)?;
                    snapshot_fs::write_branch_ref(git, branch, &head_bytes)?;
                }
                None => snapshot_fs::write_snapshot_file(git, "HEAD", &staged_head)?,
            }
            inspection::populate(&self.root, git, workspace, &resolved_head, &bytes)?;
            inspection::validate_snapshot_index(git)?;
        } else {
            snapshot_fs::write_snapshot_file(git, "HEAD", &staged_head)?;
        }
        // Cargo's build-script fingerprint watches these paths. Give the
        // private, app-created snapshot a deterministic timestamp so a fresh
        // execution does not invalidate an otherwise exact artifact hit.
        snapshot_fs::write_snapshot_file(git, "packed-refs", b"")?;
        let final_head = head::resolve_head(workspace)?;
        let final_index = workspace.open_git_file_pinned(&["index"])?;
        let final_index_metadata = final_index
            .metadata()
            .map_err(|_| denied("Task clone Git index is unavailable"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if final_index_metadata.dev() != opened.dev()
                || final_index_metadata.ino() != opened.ino()
            {
                return Err(denied("Task clone Git index changed during staging"));
            }
        }
        if final_head.commit != resolved_head.commit
            || final_head.branch != resolved_head.branch
            || final_head.source != resolved_head.source
            || snapshot_fs::read_index_bytes(final_index)? != bytes
        {
            return Err(denied("Task clone Git identity changed during staging"));
        }
        timestamps::normalize_snapshot_times(&self.root)?;
        let mut identity = sha2::Sha256::new();
        use sha2::Digest;
        identity.update(b"koolade-cargo-git-snapshot-v1\0");
        for (name, staged) in [
            ("HEAD", staged_head.as_slice()),
            ("index", staged_index.as_slice()),
            ("packed-refs", b"".as_slice()),
        ] {
            identity.update((name.len() as u64).to_be_bytes());
            identity.update(name.as_bytes());
            identity.update((staged.len() as u64).to_be_bytes());
            identity.update(staged);
        }
        snapshot_fs::sync_directory(git)?;
        snapshot_fs::sync_directory(private)?;
        snapshot_fs::sync_directory(&parent)?;
        snapshot_fs::sync_directory(staging_root)?;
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
            Ok(_) => snapshot_fs::validate_private_directory(&parent)?,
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
        snapshot_fs::validate_private_directory(&root)?;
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
