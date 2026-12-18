use super::{ClaimError, ensure_private_directory, lease_path, open_lock_file, pending_remote};
use crate::core::task_claim::RemoteFailureSettlement;
use crate::execution::contract::ExecutionLifecycleV1;
use fs2::FileExt;
use std::path::Path;

pub(crate) fn remote_failure(
    state_root: &Path,
    project: uuid::Uuid,
    task: &str,
    settlement: RemoteFailureSettlement<'_>,
    mut record_resolution: impl FnMut() -> anyhow::Result<()>,
) -> Result<(), ClaimError> {
    let RemoteFailureSettlement {
        handle,
        attempt_id,
        authorization_generation,
        worker_host_key_fingerprint,
        workspace,
        proof,
        state,
        scope,
    } = settlement;
    if handle.target.target_id.trim().is_empty()
        || scope.project != project
        || scope.planning_uid.as_deref() != Some(task)
        || scope.planning_uid.as_deref() != Some(handle.task_id.as_str())
    {
        return Err(rejected(
            "Remote recovery identity does not match the claim",
        ));
    }
    let directory = ensure_private_directory(state_root)?;
    let lock_path = lease_path(&directory, project, task);
    let lock = open_lock_file(&lock_path, false)?;
    lock.try_lock_exclusive().map_err(|error| {
        if error.kind() == std::io::ErrorKind::WouldBlock {
            rejected("An active task claim prevents remote recovery")
        } else {
            ClaimError::LocalStorage(error.to_string())
        }
    })?;
    let pending = pending_remote::read(&lock_path)?
        .ok_or_else(|| rejected("The remote claim was already settled"))?;
    if pending.handle != *handle
        || pending.attempt_id != attempt_id
        || pending.authorization_generation != authorization_generation
        || pending.worker_host_key_fingerprint != worker_host_key_fingerprint
        || pending.workspace != *workspace
        || pending.workflow_child.as_ref() != Some(scope)
        || pending.cancellation_generation != proof.map_or(0, |proof| proof.cancellation_generation)
        || pending.destination_sha != proof.and_then(|proof| proof.destination_sha.clone())
        || pending.canonical_request_sha256
            != proof.map_or_else(String::new, |proof| proof.canonical_request_sha256.clone())
        || pending.handle.target.target_id != handle.target.target_id
        || pending.handle.execution_id != handle.execution_id
        || pending.handle.task_id != handle.task_id
    {
        return Err(rejected("Remote recovery does not match the saved claim"));
    }
    // Only a worker-authenticated, fully validated terminal failure is eligible.
    // Success needs result reconciliation; cancellation and interruption stay fenced.
    if scope.definition.phase != crate::core::executable_workflow::SourceFile::Implementation
        || state != ExecutionLifecycleV1::Failed
    {
        return Err(rejected(
            "Remote outcome is not eligible for claim settlement",
        ));
    }
    proof
        .ok_or_else(|| rejected("Typed pre-command failure evidence is missing"))?
        .validate_for(handle, authorization_generation, workspace)
        .map_err(|error| rejected(&error.to_string()))?;
    // Re-run the idempotent workflow check immediately before deleting the
    // claim marker. This closes the journal-commit-to-marker-delete window.
    for _ in 0..2 {
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(&mut record_resolution)) {
            Ok(Ok(())) => {}
            Ok(Err(error)) => {
                return Err(rejected(&format!(
                    "Pre-command failure evidence could not be reconciled: {error}"
                )));
            }
            Err(_) => {
                return Err(rejected(
                    "Remote failure resolution callback panicked; the original worker fence remains",
                ));
            }
        }
    }
    pending_remote::settle(&lock_path)?;
    Ok(())
}

fn rejected(reason: &str) -> ClaimError {
    ClaimError::CoordinationRejected(reason.into())
}

pub(super) fn valid_worker_fingerprint(value: &str) -> bool {
    value.starts_with("SHA256:")
        && value.len() == 50
        && value[7..]
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/'))
}
