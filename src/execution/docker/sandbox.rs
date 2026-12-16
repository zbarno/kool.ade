//! Container configuration built only from validated application policy.

use std::path::{Path, PathBuf};

use crate::execution::errors::{ExecutionError, ExecutionErrorKind};

pub(crate) mod staging;
pub(crate) use staging::WorkspaceSnapshot;
mod bounded_cargo;
mod cargo_git_snapshot;
mod environment;
#[cfg(any(target_os = "linux", all(test, unix)))]
mod git_access;
#[cfg(target_os = "linux")]
pub(crate) mod local_passwd;
mod private_files;
pub(crate) use private_files::CargoGitSnapshot;
#[cfg(any(target_os = "linux", all(test, unix)))]
mod workspace_git;
mod workspace_identity;

pub const WORKSPACE_TARGET: &str = "/workspace";

pub(crate) fn stage_cargo_git_index(
    request: &crate::execution::contract::ExecutionRequestV1,
    workspace: &ValidatedWorkspace,
    staging_root: &Path,
    app_owned_task_clone: bool,
    body: &mut bollard::models::ContainerCreateBody,
) -> Result<Option<CargoGitSnapshot>, ExecutionError> {
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (request, workspace, staging_root, app_owned_task_clone, body);
        Ok(None)
    }
    #[cfg(target_os = "linux")]
    {
        if !app_owned_task_clone {
            return Ok(None);
        }
        let inspection = bounded_cargo::uses_implementation_git_inspection(
            request.mode,
            &request.argv,
            request.stdin.as_deref(),
        );
        if !inspection
            && !bounded_cargo::uses_bounded_rust_build(
                request.mode,
                &request.argv,
                request.stdin.as_deref(),
            )
        {
            return Ok(None);
        }
        #[cfg(unix)]
        if git_access::skip_snapshot_for_readable_metadata(inspection, || {
            workspace.git_metadata_readable_to_rootless_user()
        }) {
            return Ok(None);
        }
        let snapshot = if inspection {
            CargoGitSnapshot::plan_inspection(staging_root, &request.execution_id)?
        } else {
            CargoGitSnapshot::plan(staging_root, &request.execution_id)?
        };
        private_files::replace_git_metadata_mount(body, &snapshot.git_path())?;
        Ok(Some(snapshot))
    }
}

pub(crate) fn cleanup_cargo_git_index(
    staging_root: &Path,
    execution_id: &str,
) -> Result<(), ExecutionError> {
    CargoGitSnapshot::cleanup(staging_root, execution_id)
}
pub const OWNER_LABEL: &str = "com.koolade.owner";
pub const EXECUTION_LABEL: &str = "com.koolade.execution";
pub const TASK_LABEL: &str = "com.koolade.task";
pub const WORKSPACE_LABEL: &str = "com.koolade.workspace";
pub const POLICY_LABEL: &str = "com.koolade.policy";
pub const LEASE_LABEL: &str = "com.koolade.lease-unix-ms";
pub(crate) const PRIVATE_FILES_TARGET: &str = "/koolade-private-files";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValidatedWorkspace {
    root: PathBuf,
    git_metadata: PathBuf,
    root_identity: workspace_identity::WorkspaceObjectId,
    git_identity: workspace_identity::WorkspaceObjectId,
}

impl ValidatedWorkspace {
    /// Resolve and revalidate an application-owned task clone immediately before mount creation.
    /// Callers must obtain the root from the task-clone registry, never from request data.
    pub fn inspect(root: &Path) -> Result<Self, ExecutionError> {
        let canonical = root
            .canonicalize()
            .map_err(|_| denied("Task clone is unavailable"))?;
        let metadata = std::fs::symlink_metadata(&canonical)
            .map_err(|_| denied("Task clone metadata could not be verified"))?;
        if !metadata.is_dir() || workspace_identity::is_reparse_point(&metadata) {
            return Err(denied("Task clone root is not a real directory"));
        }
        let root_identity = workspace_identity::from_metadata(&metadata, &canonical)
            .ok_or_else(|| denied("Task clone identity cannot be verified on this platform"))?;
        let git_path = canonical.join(".git");
        let git_meta = std::fs::symlink_metadata(&git_path)
            .map_err(|_| denied("Task clone Git metadata is unavailable"))?;
        if !git_meta.is_dir() || workspace_identity::is_reparse_point(&git_meta) {
            return Err(denied("Task clone must contain a real .git directory"));
        }
        let git_identity = workspace_identity::from_metadata(&git_meta, &git_path)
            .ok_or_else(|| denied("Task clone Git metadata identity cannot be verified"))?;
        Ok(Self {
            root: canonical,
            git_metadata: git_path,
            root_identity,
            git_identity,
        })
    }

    pub fn revalidate(&self) -> Result<(), ExecutionError> {
        let current = Self::inspect(&self.root)?;
        if current != *self {
            return Err(denied("Task clone path changed before container launch"));
        }
        Ok(())
    }

    pub(super) fn root(&self) -> &Path {
        &self.root
    }

    fn root_identity(&self) -> &workspace_identity::WorkspaceObjectId {
        &self.root_identity
    }

    fn git_identity(&self) -> &workspace_identity::WorkspaceObjectId {
        &self.git_identity
    }

    #[cfg(test)]
    pub(super) fn git_metadata(&self) -> &Path {
        &self.git_metadata
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SandboxIdentity {
    pub owner_instance_id: String,
    pub policy_version: String,
    pub lease_expires_unix_ms: u64,
}

impl SandboxIdentity {
    pub fn validate(&self) -> Result<(), ExecutionError> {
        for value in [&self.owner_instance_id, &self.policy_version] {
            if value.is_empty() || value.len() > 128 || value.bytes().any(|b| b.is_ascii_control())
            {
                return Err(denied("Sandbox identity metadata is invalid"));
            }
        }
        if self.lease_expires_unix_ms == 0 {
            return Err(denied("Sandbox lease is invalid"));
        }
        Ok(())
    }
}

mod create_body;
#[cfg(any(unix, test))]
pub(crate) use bounded_cargo::uses_bounded_cargo_script;
pub(crate) use bounded_cargo::{
    incremental_profile, is_bounded_cargo_nextest_command, is_report_offline_rust_command,
    uses_bounded_rust_build, uses_implementation_git_inspection,
    uses_locked_rust_verification_nextest,
};
pub(super) use create_body::LocalBuildOptions;
pub use create_body::create_body;
#[cfg(test)]
pub(super) use create_body::create_body_with_derived_approval;
pub(super) use create_body::create_body_with_local_verification_swap;
#[cfg(test)]
pub(super) use create_body::create_body_with_private_files;
#[cfg(test)]
pub(super) use create_body::create_body_with_staged_quality_tools;

fn denied(message: &str) -> ExecutionError {
    ExecutionError::new(ExecutionErrorKind::PolicyDenied, message, false)
}
fn now_unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(u64::MAX as u128) as u64
}

#[cfg(test)]
#[path = "sandbox/tests.rs"]
mod tests;
