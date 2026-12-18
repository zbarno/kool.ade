//! Persist the remote dispatch fence independently of the process-owned lock.
use super::{ClaimError, ClaimExecutionAttempt, local_storage, open_lock_file};
use crate::execution::{
    backend::ExecutionHandleV1,
    contract::{ExecutionTarget, validate_identifier},
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{Read, Write},
    path::Path,
};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PendingRemoteDispatch {
    schema_version: u8,
    pub(super) attempt_id: String,
    pub(super) authorization_generation: String,
    #[serde(default)]
    pub(super) worker_host_key_fingerprint: String,
    started_at_utc: i64,
    pub(super) handle: ExecutionHandleV1,
    pub(super) workspace: crate::execution::contract::WorkspaceRef,
    pub(super) canonical_request_sha256: String,
    pub(super) cancellation_generation: u64,
    pub(super) destination_sha: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) workflow_child: Option<crate::persistence::telemetry::record::WorkflowChild>,
}

impl PendingRemoteDispatch {
    fn validate(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.schema_version == 3 && self.started_at_utc > 0,
            "Invalid remote dispatch marker"
        );
        validate_identifier(&self.attempt_id)?;
        validate_identifier(&self.handle.execution_id)?;
        validate_identifier(&self.handle.task_id)?;
        validate_identifier(&self.authorization_generation)?;
        self.workspace.validate()?;
        self.handle.target.validate()?;
        anyhow::ensure!(
            crate::execution::remote::protocol::valid_sha256(&self.canonical_request_sha256)
                && self.cancellation_generation > 0
                && self
                    .destination_sha
                    .as_deref()
                    .is_none_or(crate::execution::contract::is_valid_sha),
            "Invalid remote dispatch proof identity"
        );
        anyhow::ensure!(
            matches!(
                &self.handle.target.location,
                crate::execution::contract::TargetLocation::Remote { .. }
            ) && self.handle.request_sequence > 0,
            "Invalid remote dispatch operation identity"
        );
        anyhow::ensure!(
            self.workspace.task_id == self.handle.task_id
                && self.workflow_child.as_ref().is_none_or(|scope| {
                    self.workspace.project_id == scope.project.to_string()
                        && scope.planning_uid.as_deref() == Some(self.workspace.task_id.as_str())
                }),
            "Remote dispatch workspace does not match its saved scope"
        );
        anyhow::ensure!(
            self.worker_host_key_fingerprint.is_empty()
                || super::reconcile::valid_worker_fingerprint(&self.worker_host_key_fingerprint),
            "Invalid remote worker identity fingerprint"
        );
        Ok(())
    }
}

pub(super) fn ensure_settled(lock_path: &Path) -> Result<(), ClaimError> {
    let Some(pending) = read(lock_path)? else {
        return Ok(());
    };
    Err(ClaimError::UnresolvedRemote {
        attempt_id: pending.attempt_id,
        authorization_generation: pending.authorization_generation,
        worker_host_key_fingerprint: pending.worker_host_key_fingerprint,
        handle: Box::new(pending.handle),
        workspace: Box::new(pending.workspace),
        observation: None,
        workflow_child: pending.workflow_child.map(Box::new),
    })
}

pub(super) fn read(lock_path: &Path) -> Result<Option<PendingRemoteDispatch>, ClaimError> {
    let path = lock_path.with_extension("remote-attempt.json");
    match fs::symlink_metadata(&path) {
        Ok(metadata) if metadata.is_file() && !metadata.file_type().is_symlink() => {}
        Ok(_) => {
            return Err(ClaimError::LocalStorage(
                "Remote dispatch marker is not a regular file".into(),
            ));
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(local_storage(error)),
    }
    let mut data = Vec::new();
    open_lock_file(&path, false)?
        .take(4097)
        .read_to_end(&mut data)
        .map_err(local_storage)?;
    if data.len() > 4096 {
        return Err(ClaimError::LocalStorage(
            "Remote dispatch marker is too large".into(),
        ));
    }
    let pending: PendingRemoteDispatch = serde_json::from_slice(&data)
        .map_err(|_| ClaimError::LocalStorage("Remote dispatch marker is invalid".into()))?;
    pending
        .validate()
        .map_err(|error| ClaimError::LocalStorage(error.to_string()))?;
    Ok(Some(pending))
}

pub(super) fn record(
    lock_path: &Path,
    attempt: &ClaimExecutionAttempt,
    dispatch: &ExecutionHandleV1,
    request: &crate::execution::contract::ExecutionRequestV1,
    workspace: &crate::execution::contract::WorkspaceRef,
    authorization_generation: &str,
    workflow_child: Option<&crate::persistence::telemetry::record::WorkflowChild>,
) -> Result<(), ClaimError> {
    if dispatch.target != ExecutionTarget::remote(attempt.worker_id.as_str()) {
        return Err(ClaimError::CoordinationRejected(
            "Remote dispatch worker does not match the claimed attempt".into(),
        ));
    }
    if workspace.task_id != dispatch.task_id
        || request.execution_id != dispatch.execution_id
        || request.task_id != dispatch.task_id
        || request.workspace != *workspace
        || request.authorization_generation != authorization_generation
        || request.request_sequence != dispatch.request_sequence
        || request.target != dispatch.target
        || crate::execution::contract::validate_identifier(authorization_generation).is_err()
    {
        return Err(ClaimError::CoordinationRejected(
            "Remote dispatch workspace or authorization does not match the claim".into(),
        ));
    }
    let marker = PendingRemoteDispatch {
        schema_version: 3,
        attempt_id: attempt.attempt_id.clone(),
        authorization_generation: authorization_generation.to_owned(),
        worker_host_key_fingerprint: attempt.worker_host_key_fingerprint.clone(),
        started_at_utc: attempt.started_at_utc,
        handle: dispatch.clone(),
        workspace: workspace.clone(),
        canonical_request_sha256: crate::execution::remote::protocol::canonical_request_sha256(
            request,
            &dispatch.target.target_id,
        )
        .map_err(|error| ClaimError::CoordinationRejected(error.to_string()))?,
        cancellation_generation: request.cancellation_generation,
        destination_sha: request.destination_sha.clone(),
        workflow_child: workflow_child.cloned(),
    };
    marker
        .validate()
        .map_err(|error| ClaimError::CoordinationRejected(error.to_string()))?;
    let directory = directory(lock_path)?;
    let mut file = tempfile::NamedTempFile::new_in(directory).map_err(local_storage)?;
    let marker =
        serde_json::to_vec(&marker).map_err(|error| ClaimError::LocalStorage(error.to_string()))?;
    file.write_all(&marker).map_err(local_storage)?;
    file.as_file().sync_all().map_err(local_storage)?;
    file.persist_noclobber(lock_path.with_extension("remote-attempt.json"))
        .map_err(|error| local_storage(error.error))?;
    sync_directory(directory)
}

pub(super) fn settle(lock_path: &Path) -> Result<(), ClaimError> {
    fs::remove_file(lock_path.with_extension("remote-attempt.json")).map_err(local_storage)?;
    sync_directory(directory(lock_path)?)
}

fn directory(path: &Path) -> Result<&Path, ClaimError> {
    path.parent()
        .ok_or_else(|| ClaimError::LocalStorage("Missing task fence directory".into()))
}

#[cfg(unix)]
fn sync_directory(path: &Path) -> Result<(), ClaimError> {
    use std::os::unix::fs::OpenOptionsExt;

    fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(path)
        .and_then(|directory| directory.sync_all())
        .map_err(local_storage)
}

#[cfg(not(unix))]
fn sync_directory(_path: &Path) -> Result<(), ClaimError> {
    Ok(())
}
