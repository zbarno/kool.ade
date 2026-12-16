use crate::execution::errors::{ExecutionError, ExecutionErrorKind};

impl super::super::ExecutionSession {
    pub(super) async fn refresh_and_prepare_remote_capacity(&self) -> Result<(), ExecutionError> {
        let crate::execution::contract::TargetLocation::Remote { worker_id } =
            &self.target.location
        else {
            return Ok(());
        };
        if !self.has_remote_capacity_lease()? {
            return Ok(());
        }
        let probe = self.backend.probe(&self.target).await?;
        let capabilities = probe.capabilities.ok_or_else(|| {
            ExecutionError::new(
                ExecutionErrorKind::WorkerIncompatible,
                "Remote worker did not report execution capacity",
                false,
            )
        })?;
        let registration = crate::persistence::remote_workers::get(worker_id)
            .map_err(|_| super::internal_error())?
            .ok_or_else(|| {
                ExecutionError::new(
                    ExecutionErrorKind::WorkerIncompatible,
                    "Remote worker enrollment is unavailable",
                    false,
                )
            })?;
        if !registration.enabled {
            return Err(ExecutionError::new(
                ExecutionErrorKind::WorkerIncompatible,
                "Remote worker is disabled",
                false,
            ));
        }
        let max_jobs = capabilities
            .maximum_execution_count
            .map_or(registration.max_jobs, |maximum| {
                maximum.min(registration.max_jobs)
            });
        self.prepare_remote_capacity_start(
            max_jobs,
            capabilities.current_execution_count,
            worker_id,
            &registration.host_key_fingerprint,
        )
    }
}
