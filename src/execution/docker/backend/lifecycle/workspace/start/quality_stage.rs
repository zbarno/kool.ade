use crate::execution::{docker::backend::DockerExecutionBackend, errors::ExecutionError};

use super::super::super::runtime::RuntimeExecution;
use super::super::quality_tools;

pub(super) async fn stage_if_enabled(
    tools: Option<&quality_tools::QualityTools>,
    backend: &DockerExecutionBackend,
    container_id: &str,
    execution_id: &str,
    deadline: tokio::time::Instant,
    execution: &mut RuntimeExecution,
) -> Result<(), ExecutionError> {
    let Some(tools) = tools else {
        return Ok(());
    };
    let result = tokio::time::timeout_at(
        deadline,
        super::super::extract_archive(
            backend,
            container_id,
            quality_tools::destination(),
            &tools.archive,
            false,
        ),
    )
    .await;
    match result {
        Ok(Ok(())) => Ok(()),
        Ok(Err(error)) => fail(backend, container_id, execution_id, execution, error).await,
        Err(_) => {
            let error = super::start_helpers::deadline_error();
            fail(backend, container_id, execution_id, execution, error).await
        }
    }
}

async fn fail(
    backend: &DockerExecutionBackend,
    container_id: &str,
    execution_id: &str,
    execution: &mut RuntimeExecution,
    error: ExecutionError,
) -> Result<(), ExecutionError> {
    super::cleanup_created_container(backend, container_id, execution_id).await;
    execution.fail_start(error.clone())?;
    Err(error)
}
