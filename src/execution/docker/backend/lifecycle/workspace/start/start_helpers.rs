use crate::execution::errors::{ExecutionError, ExecutionErrorKind};
use std::time::{Duration, Instant};

use crate::execution::{
    contract::ExecutionRequestV1,
    docker::{
        backend::{DockerExecutionBackend, PreparedDerivedImage},
        images::SelectedImage,
        sandbox::{LocalBuildOptions, SandboxIdentity, ValidatedWorkspace},
    },
};

use super::super::quality_tools::QualityTools;

pub(super) fn sandbox_body(
    backend: &DockerExecutionBackend,
    request: &ExecutionRequestV1,
    workspace: &ValidatedWorkspace,
    identity: &SandboxIdentity,
    image: &SelectedImage,
    derived_approval: Option<&PreparedDerivedImage>,
    quality_tools: Option<&QualityTools>,
) -> Result<
    (
        bollard::models::ContainerCreateBody,
        Option<crate::execution::docker::sandbox::CargoGitSnapshot>,
    ),
    ExecutionError,
> {
    let private_files_root = backend
        .resolver
        .private_files_mount_root(&request.execution_id)?;
    let local_swap = backend.local_rust_build_swap()?;
    let mut body = crate::execution::docker::sandbox::create_body_with_local_verification_swap(
        request,
        workspace,
        identity,
        image,
        derived_approval,
        private_files_root.as_deref(),
        LocalBuildOptions {
            stage_quality_tools: quality_tools.is_some(),
            local_swap: local_swap
                .as_ref()
                .map(|(budget, swap_bytes)| (budget, *swap_bytes)),
        },
    )?;
    let git_snapshot = crate::execution::docker::sandbox::stage_cargo_git_index(
        request,
        workspace,
        &backend.resolver.staging_root(),
        backend.resolver.is_app_owned_task_clone(),
        &mut body,
    )?;
    Ok((body, git_snapshot))
}

pub(super) fn elapsed_millis(started: Instant) -> u64 {
    started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64
}

pub(super) fn engine_operation_error(
    operation: &str,
    error: bollard::errors::Error,
) -> ExecutionError {
    let details = match error {
        bollard::errors::Error::DockerResponseServerError {
            status_code,
            message,
        } => format!(
            "Docker API returned HTTP {status_code}: {}",
            safe_detail(&message)
        ),
        _ => format!("Docker Engine {operation} request failed"),
    };
    ExecutionError::new(
        ExecutionErrorKind::WorkerDisconnected,
        format!("{operation} failed: {details}"),
        true,
    )
}

pub(super) fn deadline_instant(deadline_unix_ms: u64) -> tokio::time::Instant {
    tokio::time::Instant::now()
        + Duration::from_millis(deadline_unix_ms.saturating_sub(super::now_unix_ms()))
}

pub(super) fn deadline_error() -> ExecutionError {
    ExecutionError::new(
        ExecutionErrorKind::DeadlineExceeded,
        "Execution deadline elapsed while preparing the Docker workspace",
        false,
    )
}

fn safe_detail(message: &str) -> String {
    let mut result = String::new();
    for word in message.split_whitespace() {
        if !result.is_empty() {
            result.push(' ');
        }
        if word.starts_with('/') {
            result.push_str("<path>");
        } else {
            result.push_str(word);
        }
        if result.chars().count() >= 256 {
            break;
        }
    }
    result
}
