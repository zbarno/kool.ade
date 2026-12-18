use super::{ClaimError, ClaimExecutionAttempt, ClaimExecutionAttemptStatus, ClaimLease};
use fs2::FileExt;

mod files;
mod pending_remote;
pub(super) mod reconcile;
use files::{
    ensure_private_directory, lease_path, local_storage, open_lock_file, same_file,
    validate_private_directory, write_token,
};
use std::{fs, io::Read, path::Path};

impl ClaimLease {
    pub(crate) fn acquire(
        state_root: &Path,
        project_uid: uuid::Uuid,
        task_uid: &str,
    ) -> Result<Self, ClaimError> {
        if task_uid.trim().is_empty() {
            return Err(ClaimError::CoordinationRejected(
                "Task identity is empty".into(),
            ));
        }
        let directory = ensure_private_directory(state_root)?;
        let lock_path = lease_path(&directory, project_uid, task_uid);
        let lock = open_lock_file(&lock_path, true)?;
        match lock.try_lock_exclusive() {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                return Err(ClaimError::AlreadyClaimed);
            }
            Err(error) => return Err(ClaimError::LocalStorage(error.to_string())),
        }
        pending_remote::ensure_settled(&lock_path)?;
        let token = uuid::Uuid::new_v4().hyphenated().to_string();
        write_token(&lock, &token)?;
        Ok(Self {
            lock,
            lock_path,
            token,
            execution_attempt: None,
            workflow_child: None,
        })
    }

    pub(crate) fn is_held_by_another_process(
        state_root: &Path,
        project_uid: uuid::Uuid,
        task_uid: &str,
    ) -> Result<bool, ClaimError> {
        if task_uid.trim().is_empty() {
            return Err(ClaimError::CoordinationRejected(
                "Task identity is empty".into(),
            ));
        }
        if !state_root.is_absolute() {
            return Err(ClaimError::LocalStorage(
                "KOOLADE_HOME must resolve to an absolute path".into(),
            ));
        }
        let root_metadata = match fs::symlink_metadata(state_root) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(local_storage(error)),
        };
        if !root_metadata.is_dir() || root_metadata.file_type().is_symlink() {
            return Err(ClaimError::LocalStorage(
                "KOOLADE_HOME is not a trusted directory".into(),
            ));
        }
        let directory = state_root.join("task-fences");
        let metadata = match fs::symlink_metadata(&directory) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(local_storage(error)),
        };
        if !metadata.is_dir() || metadata.file_type().is_symlink() {
            return Err(ClaimError::LocalStorage(
                "Task fence directory is not a trusted directory".into(),
            ));
        }
        validate_private_directory(&metadata)?;
        let path = lease_path(&directory, project_uid, task_uid);
        match fs::symlink_metadata(&path) {
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(local_storage(error)),
        };
        let lock = open_lock_file(&path, false)?;
        match lock.try_lock_exclusive() {
            Ok(()) => {
                FileExt::unlock(&lock).map_err(local_storage)?;
                Ok(false)
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => Ok(true),
            Err(error) => Err(local_storage(error)),
        }
    }

    pub(crate) fn verify(&self) -> Result<(), ClaimError> {
        let mut current = String::new();
        let mut file = open_lock_file(&self.lock_path, false)?;
        file.read_to_string(&mut current).map_err(local_storage)?;
        if current != self.token || !same_file(&self.lock, &file).map_err(local_storage)? {
            return Err(ClaimError::CoordinationRejected(
                "The local task fence was replaced or is no longer valid".into(),
            ));
        }
        Ok(())
    }

    pub(crate) fn begin_execution_attempt(
        &mut self,
        attempt: ClaimExecutionAttempt,
    ) -> Result<(), ClaimError> {
        if !uuid::Uuid::parse_str(&attempt.attempt_id)
            .is_ok_and(|id| id.hyphenated().to_string() == attempt.attempt_id)
            || attempt.started_at_utc <= 0
            || attempt.worker_id.trim().is_empty()
            || attempt.worker_id.len() > 512
            || !reconcile::valid_worker_fingerprint(&attempt.worker_host_key_fingerprint)
        {
            return Err(ClaimError::CoordinationRejected(
                "Local execution attempt metadata is invalid".into(),
            ));
        }
        self.verify()?;
        if self
            .execution_attempt
            .as_ref()
            .is_some_and(|active| active.status == ClaimExecutionAttemptStatus::Running)
        {
            return Err(ClaimError::CoordinationRejected(
                "The running remote execution attempt must be reconciled before starting another."
                    .into(),
            ));
        }
        self.execution_attempt = Some(attempt);
        Ok(())
    }

    pub(super) fn unresolved_workflow_execution(
        &self,
        scope: &crate::persistence::telemetry::record::WorkflowChild,
    ) -> Result<Option<uuid::Uuid>, ClaimError> {
        self.verify()?;
        let Some(remote) = pending_remote::read(&self.lock_path)? else {
            return Ok(None);
        };
        if remote.workflow_child.as_ref() != Some(scope) {
            return Err(ClaimError::CoordinationRejected(
                "The unresolved remote execution belongs to a different workflow attempt.".into(),
            ));
        }
        uuid::Uuid::parse_str(&remote.handle.execution_id)
            .map(Some)
            .map_err(|error| ClaimError::LocalStorage(error.to_string()))
    }

    pub(crate) fn record_execution_dispatch(
        &mut self,
        attempt_id: &str,
        dispatch: &crate::execution::backend::ExecutionHandleV1,
        request: &crate::execution::contract::ExecutionRequestV1,
        workspace: &crate::execution::contract::WorkspaceRef,
        authorization_generation: &str,
    ) -> Result<(), ClaimError> {
        self.verify_execution_attempt(attempt_id)?;
        let attempt = self.execution_attempt.as_mut().ok_or_else(|| {
            ClaimError::CoordinationRejected("Missing remote execution attempt".into())
        })?;
        pending_remote::record(
            &self.lock_path,
            attempt,
            dispatch,
            request,
            workspace,
            authorization_generation,
            self.workflow_child.as_ref(),
        )?;
        attempt.status = ClaimExecutionAttemptStatus::Running;
        Ok(())
    }

    pub(crate) fn set_execution_attempt_status(
        &mut self,
        attempt_id: &str,
        status: ClaimExecutionAttemptStatus,
    ) -> Result<(), ClaimError> {
        self.verify()?;
        let Some(attempt) = self.execution_attempt.as_mut() else {
            return Err(ClaimError::CoordinationRejected(
                "No local execution attempt is active".into(),
            ));
        };
        if attempt.attempt_id != attempt_id {
            return Err(ClaimError::CoordinationRejected(
                "Local execution attempt was superseded".into(),
            ));
        }
        if let (
            ClaimExecutionAttemptStatus::Running,
            ClaimExecutionAttemptStatus::Finished | ClaimExecutionAttemptStatus::ConfirmedLost,
        ) = (attempt.status, status)
        {
            pending_remote::settle(&self.lock_path)?;
        }
        attempt.status = status;
        Ok(())
    }

    pub(crate) fn verify_execution_attempt(&self, attempt_id: &str) -> Result<(), ClaimError> {
        self.verify()?;
        if self.execution_attempt.as_ref().is_some_and(|attempt| {
            attempt.attempt_id == attempt_id
                && attempt.status != ClaimExecutionAttemptStatus::ConfirmedLost
        }) {
            Ok(())
        } else {
            Err(ClaimError::CoordinationRejected(
                "Local execution attempt is no longer current".into(),
            ))
        }
    }
}
