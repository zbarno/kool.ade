//! Bounded task-clone staging and optimistic change synchronization.
mod archive;
mod artifacts;
#[cfg(any(windows, test))]
mod bounded_child;
mod failure;
#[cfg(target_os = "linux")]
mod nextest_report_store;
mod reviewed;
mod sync;
mod synchronize;
pub(crate) use synchronize::NextestReportObservation;
pub(crate) use synchronize::synchronize;
pub(crate) use synchronize::synchronize_with_optional_nextest_report_observation;
pub(crate) use synchronize::{collect_artifacts, synchronize_with_optional_nextest_report};
#[cfg(test)]
pub(crate) use synchronize::{synchronize_with_artifacts, synchronize_with_source_output_policy};

use super::ValidatedWorkspace;
use crate::execution::errors::{ExecutionError, ExecutionErrorKind};
use std::path::PathBuf;

pub(crate) const MAX_STAGED_BYTES: u64 = 512 * 1024 * 1024;
const MAX_ENTRIES: usize = 100_000;
pub(crate) use failure::scoped_capture_failure_reason;
pub(crate) use reviewed::capture_reviewed;
#[cfg(test)]
pub(crate) use reviewed::verify_snapshot_matches_git_tree;

#[derive(Clone, Debug)]
pub(crate) struct WorkspaceSnapshot {
    pub(crate) archive: Vec<u8>,
    pub(crate) manifest: archive::Manifest,
    pub(crate) scope_root: Option<PathBuf>,
    /// Present only when bound to bytes written into an app-owned Git snapshot.
    staged_git_identity: Option<String>,
    /// Persisted manifests omit staged Git provenance, so recovered snapshots
    /// must not restore or publish Cargo artifacts until provenance is proven.
    cache_provenance_missing: bool,
}

impl WorkspaceSnapshot {
    pub(crate) fn staged_git_identity(&self) -> Option<&str> {
        self.staged_git_identity.as_deref()
    }

    pub(crate) fn cache_provenance_missing(&self) -> bool {
        self.cache_provenance_missing
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn bind_staged_git_identity(&mut self, identity: String) {
        self.staged_git_identity = Some(identity);
    }

    pub(crate) fn runtime_copy(&self) -> Self {
        Self {
            archive: Vec::new(),
            manifest: self.manifest.clone(),
            scope_root: self.scope_root.clone(),
            staged_git_identity: self.staged_git_identity.clone(),
            cache_provenance_missing: self.cache_provenance_missing,
        }
    }

    pub(crate) fn record_entries(
        &self,
    ) -> Vec<crate::persistence::execution_records::ExecutionWorkspaceEntryV1> {
        self.manifest
            .iter()
            .map(|(path, fingerprint)| {
                use crate::persistence::execution_records::{
                    ExecutionWorkspaceEntryKindV1 as Kind, ExecutionWorkspaceEntryV1 as Entry,
                };
                let (kind, sha256, size_bytes, mode) = match fingerprint {
                    archive::Fingerprint::Directory => (Kind::Directory, None, 0, 0o755),
                    archive::Fingerprint::File { sha256, size, mode } => {
                        (Kind::File, Some(sha256.clone()), *size, *mode)
                    }
                };
                Entry {
                    relative_path: path.to_string_lossy().into_owned(),
                    kind,
                    sha256,
                    size_bytes,
                    mode,
                }
            })
            .collect()
    }

    pub(crate) fn from_record_entries(
        entries: &[crate::persistence::execution_records::ExecutionWorkspaceEntryV1],
        scope_root: Option<PathBuf>,
    ) -> Result<Self, ExecutionError> {
        use crate::persistence::execution_records::ExecutionWorkspaceEntryKindV1 as Kind;
        let mut manifest = archive::Manifest::new();
        if scope_root.as_ref().is_some_and(|scope| {
            scope.as_os_str().is_empty()
                || scope.is_absolute()
                || (scope != std::path::Path::new(".")
                    && scope
                        .components()
                        .any(|part| !matches!(part, std::path::Component::Normal(_))))
        }) {
            return Err(failure("Persisted scoped workspace root is invalid"));
        }
        for entry in entries {
            let path = PathBuf::from(&entry.relative_path);
            archive::validate_relative(&path)
                .map_err(|_| failure("Persisted workspace baseline is invalid"))?;
            let scoped_ancestor = scope_root.as_ref().is_some_and(|scope| {
                scope != std::path::Path::new(".") && scope.starts_with(&path)
            });
            if scope_root.as_ref().is_some_and(|scope| {
                scope != std::path::Path::new(".") && !path.starts_with(scope) && !scoped_ancestor
            }) {
                return Err(failure(
                    "Persisted workspace baseline escapes its scoped write grant",
                ));
            }
            if archive::contains_git_metadata(&path) {
                return Err(failure(
                    "Persisted workspace baseline includes Git metadata",
                ));
            }
            let fingerprint = match entry.kind {
                Kind::Directory => archive::Fingerprint::Directory,
                Kind::File => archive::Fingerprint::File {
                    sha256: entry
                        .sha256
                        .clone()
                        .ok_or_else(|| failure("Persisted workspace baseline is incomplete"))?,
                    size: entry.size_bytes,
                    mode: entry.mode,
                },
            };
            if scoped_ancestor && fingerprint != archive::Fingerprint::Directory {
                return Err(failure(
                    "Persisted scoped workspace ancestor is not a directory",
                ));
            }
            if manifest.insert(path, fingerprint).is_some() {
                return Err(failure(
                    "Persisted workspace baseline contains duplicate paths",
                ));
            }
        }
        Ok(Self {
            archive: Vec::new(),
            manifest,
            scope_root,
            staged_git_identity: None,
            cache_provenance_missing: true,
        })
    }
}

pub(crate) fn capture(
    workspace: &ValidatedWorkspace,
    budget: u64,
    read_only: bool,
) -> Result<WorkspaceSnapshot, ExecutionError> {
    workspace.revalidate()?;
    let limit = budget.min(MAX_STAGED_BYTES);
    archive::capture_excluding(
        workspace.root(),
        workspace.root_identity(),
        None,
        limit,
        read_only,
        MAX_ENTRIES,
        &[],
    )
    .map(|mut snapshot| {
        snapshot.scope_root = None;
        snapshot
    })
    .map_err(|_| failure("Workspace cannot be staged safely within its size limit"))
}

/// Capture planning input without potentially huge local Cargo build output.
/// This baseline is read-only and is never used to synchronize workspace writes.
pub(crate) fn capture_planning_read_only(
    workspace: &ValidatedWorkspace,
    budget: u64,
) -> Result<WorkspaceSnapshot, ExecutionError> {
    workspace.revalidate()?;
    let limit = budget.min(MAX_STAGED_BYTES);
    archive::capture_excluding(
        workspace.root(),
        workspace.root_identity(),
        None,
        limit,
        true,
        MAX_ENTRIES,
        &["target".to_owned()],
    )
    .map(|mut snapshot| {
        snapshot.scope_root = None;
        snapshot
    })
    .map_err(|_| failure("Workspace cannot be staged safely within its size limit"))
}

/// Capture the controller apply baseline using only files staged to a remote
/// worker. Excluded private files stay outside both the transfer and the
/// baseline, so an absent remote copy cannot delete the local source file.
pub(crate) fn capture_remote(
    workspace: &ValidatedWorkspace,
    budget: u64,
    read_only: bool,
    excluded_paths: &[String],
) -> Result<WorkspaceSnapshot, ExecutionError> {
    workspace.revalidate()?;
    let limit = budget.min(MAX_STAGED_BYTES);
    archive::capture_excluding(
        workspace.root(),
        workspace.root_identity(),
        None,
        limit,
        read_only,
        MAX_ENTRIES,
        excluded_paths,
    )
    .map(|mut snapshot| {
        snapshot.scope_root = None;
        snapshot
    })
    .map_err(|_| failure("Workspace cannot be staged safely within its size limit"))
}

pub(crate) fn capture_scoped(
    workspace: &ValidatedWorkspace,
    root_relative: &str,
    budget: u64,
) -> Result<WorkspaceSnapshot, ExecutionError> {
    workspace.revalidate()?;
    let limit = budget.min(MAX_STAGED_BYTES);
    let excluded_paths: Vec<String> = Vec::new();
    #[cfg(windows)]
    let captured = archive::capture_excluding(
        workspace.root(),
        workspace.root_identity(),
        Some(std::path::Path::new(root_relative)),
        limit,
        false,
        MAX_ENTRIES,
        &excluded_paths,
    );
    #[cfg(not(windows))]
    let captured = {
        checked_scope(workspace.root(), root_relative)?;
        archive::capture_excluding(
            workspace.root(),
            workspace.root_identity(),
            Some(std::path::Path::new(root_relative)),
            limit,
            false,
            MAX_ENTRIES,
            &excluded_paths,
        )
    };
    let mut snapshot = captured.map_err(|error| {
        failure(&format!(
            "Scoped workspace cannot be staged safely: {}",
            scoped_capture_failure_reason(&error)
        ))
    })?;
    let prefix = if root_relative == "." {
        PathBuf::new()
    } else {
        PathBuf::from(root_relative)
    };
    snapshot.manifest = snapshot
        .manifest
        .into_iter()
        .map(|(path, fingerprint)| (prefix.join(path), fingerprint))
        .collect();
    let mut ancestor = PathBuf::new();
    let components = prefix.components().collect::<Vec<_>>();
    for component in components {
        ancestor.push(component);
        snapshot
            .manifest
            .insert(ancestor.clone(), archive::Fingerprint::Directory);
    }
    if snapshot.manifest.len() > MAX_ENTRIES {
        return Err(failure(
            "Scoped workspace has too many entries to stage safely",
        ));
    }
    snapshot.scope_root = Some(PathBuf::from(root_relative));
    Ok(snapshot)
}

fn checked_scope(root: &std::path::Path, relative: &str) -> Result<PathBuf, ExecutionError> {
    if relative == "." {
        return root
            .canonicalize()
            .map_err(|_| failure("Scoped workspace directory is unavailable"));
    }
    let path = PathBuf::from(relative);
    if relative.is_empty()
        || relative.contains('\\')
        || path
            .components()
            .any(|part| !matches!(part, std::path::Component::Normal(_)))
        || archive::contains_git_metadata(&path)
    {
        return Err(failure("Scoped workspace path is invalid"));
    }
    let joined = root.join(&path);
    let mut cursor = root.to_path_buf();
    for component in path.components() {
        let std::path::Component::Normal(name) = component else {
            return Err(failure("Scoped workspace path is invalid"));
        };
        cursor.push(name);
        let metadata = std::fs::symlink_metadata(&cursor)
            .map_err(|_| failure("Scoped workspace directory is unavailable"))?;
        if metadata.file_type().is_symlink() || !metadata.is_dir() {
            return Err(failure(
                "Scoped workspace path contains a symlink or non-directory",
            ));
        }
    }
    let canonical = joined
        .canonicalize()
        .map_err(|_| failure("Scoped workspace directory is unavailable"))?;
    if !canonical.starts_with(root) || !canonical.is_dir() {
        return Err(failure("Scoped workspace directory escapes the task clone"));
    }
    Ok(canonical)
}

fn failure(message: &str) -> ExecutionError {
    ExecutionError::new(ExecutionErrorKind::ExecutionFailed, message, false)
}

#[cfg(test)]
#[path = "staging/tests.rs"]
mod tests;
