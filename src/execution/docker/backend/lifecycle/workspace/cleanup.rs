use std::time::Duration;

use bollard::query_parameters::InspectContainerOptionsBuilder;

use crate::execution::docker::backend::DockerExecutionBackend;

pub(in crate::execution::docker::backend::lifecycle) fn cleanup_cargo_git_snapshot(
    backend: &DockerExecutionBackend,
    execution_id: &str,
) -> Result<(), crate::execution::errors::ExecutionError> {
    if backend.resolver.is_app_owned_task_clone() {
        crate::execution::docker::sandbox::cleanup_cargo_git_index(
            &backend.resolver.staging_root(),
            execution_id,
        )
    } else {
        Ok(())
    }
}

pub(super) async fn cleanup_created_container(
    backend: &DockerExecutionBackend,
    container_id: &str,
    execution_id: &str,
) {
    if !matches!(
        tokio::time::timeout(
            Duration::from_secs(5),
            super::super::control::verify_owned(backend, container_id, execution_id),
        )
        .await,
        Ok(Ok(()))
    ) {
        return;
    }
    let stopped = tokio::time::timeout(
        Duration::from_secs(2),
        backend.docker.stop_container(
            container_id,
            Some(bollard::query_parameters::StopContainerOptions {
                t: Some(1),
                ..Default::default()
            }),
        ),
    )
    .await
    .is_ok_and(|result| result.is_ok());
    if !stopped {
        let _ = tokio::time::timeout(
            Duration::from_secs(2),
            backend.docker.kill_container(
                container_id,
                None::<bollard::query_parameters::KillContainerOptions>,
            ),
        )
        .await;
    }
    let removed = tokio::time::timeout(
        Duration::from_secs(3),
        backend.docker.remove_container(
            container_id,
            Some(bollard::query_parameters::RemoveContainerOptions {
                force: true,
                ..Default::default()
            }),
        ),
    )
    .await
    .is_ok_and(|result| result.is_ok());
    if removed {
        let _ = cleanup_cargo_git_snapshot(backend, execution_id);
    }
}

pub(super) async fn cleanup_named_container(
    backend: &DockerExecutionBackend,
    name: &str,
    execution_id: &str,
) {
    let inspected = tokio::time::timeout(
        Duration::from_secs(3),
        backend.docker.inspect_container(
            name,
            Some(
                InspectContainerOptionsBuilder::default()
                    .size(false)
                    .build(),
            ),
        ),
    )
    .await;
    let info = match inspected {
        Ok(Ok(info)) => info,
        Ok(Err(bollard::errors::Error::DockerResponseServerError {
            status_code: 404, ..
        })) => {
            let _ = cleanup_cargo_git_snapshot(backend, execution_id);
            return;
        }
        _ => return,
    };
    let labels = info
        .config
        .and_then(|config| config.labels)
        .unwrap_or_default();
    if labels
        .get(crate::execution::docker::sandbox::OWNER_LABEL)
        .map(String::as_str)
        != Some(&backend.identity.owner_instance_id)
        || labels
            .get(crate::execution::docker::sandbox::EXECUTION_LABEL)
            .map(String::as_str)
            != Some(execution_id)
    {
        return;
    }
    let removed = tokio::time::timeout(
        Duration::from_secs(3),
        backend.docker.remove_container(
            name,
            Some(bollard::query_parameters::RemoveContainerOptions {
                force: true,
                ..Default::default()
            }),
        ),
    )
    .await
    .is_ok_and(|result| result.is_ok());
    if removed {
        let _ = cleanup_cargo_git_snapshot(backend, execution_id);
    }
}
