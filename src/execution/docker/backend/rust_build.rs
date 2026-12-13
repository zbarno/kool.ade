use crate::execution::{contract::ResourceBudgetV1, errors::ExecutionError};

use super::DockerExecutionBackend;

impl DockerExecutionBackend {
    pub(crate) fn configure_local_rust_build_swap(
        &self,
        budget: ResourceBudgetV1,
        swap_bytes: u64,
    ) -> Result<(), ExecutionError> {
        let mut config = self.local_rust_build_swap.lock().map_err(|_| {
            super::internal_error_with_context("configuring the local Rust verification swap")
        })?;
        *config = Some((budget, swap_bytes));
        Ok(())
    }

    pub(super) fn local_rust_build_swap(
        &self,
    ) -> Result<Option<(ResourceBudgetV1, u64)>, ExecutionError> {
        self.local_rust_build_swap
            .lock()
            .map(|config| config.clone())
            .map_err(|_| super::internal_error_with_context("reading local Rust verification swap"))
    }
}
