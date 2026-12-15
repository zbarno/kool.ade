use crate::execution::{
    backend::BackendProbeV1,
    docker::prerequisites::DEFAULT_MINIMUM_FREE_BYTES,
    errors::{ExecutionError, ExecutionErrorKind},
};

pub(super) fn local_environment_unavailable(probe: &BackendProbeV1) -> ExecutionError {
    let available_bytes = probe
        .capabilities
        .as_ref()
        .and_then(|capabilities| capabilities.disk_available_bytes);
    local_environment_unavailable_for_disk(available_bytes)
}

fn local_environment_unavailable_for_disk(available_bytes: Option<u64>) -> ExecutionError {
    let disk_is_low =
        available_bytes.is_some_and(|available| available < DEFAULT_MINIMUM_FREE_BYTES);
    let message = if disk_is_low {
        format!(
            "Free at least {} GiB in Docker storage or application staging, then retry",
            DEFAULT_MINIMUM_FREE_BYTES / (1024 * 1024 * 1024)
        )
    } else {
        "Docker Engine does not meet the local execution requirements".into()
    };
    ExecutionError::new(ExecutionErrorKind::EnvironmentUnavailable, message, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::execution::{backend::BackendCapabilitiesV1, contract::ResourceBudgetV1};

    #[test]
    fn insufficient_disk_error_uses_shared_minimum_and_is_path_free() {
        let error = local_environment_unavailable(&probe_with_disk(DEFAULT_MINIMUM_FREE_BYTES - 1));

        assert_eq!(
            error.message,
            format!(
                "Free at least {} GiB in Docker storage or application staging, then retry",
                DEFAULT_MINIMUM_FREE_BYTES / (1024 * 1024 * 1024)
            )
        );
        assert!(!error.message.contains('/'));
        assert!(!error.message.contains('\\'));
    }

    fn probe_with_disk(available_bytes: u64) -> BackendProbeV1 {
        BackendProbeV1 {
            wire_version: 1,
            available: false,
            compatible: false,
            architecture: None,
            failure: Some(ExecutionErrorKind::EnvironmentUnavailable),
            capabilities: Some(BackendCapabilitiesV1 {
                app_version: "test".into(),
                docker_version: None,
                docker_api_version: None,
                docker_rootless: None,
                docker_desktop: Some(false),
                linux_containers: Some(true),
                seccomp_enabled: Some(true),
                memory_limit: Some(true),
                cpu_quota: Some(true),
                pids_limit: Some(true),
                disk_available_bytes: Some(available_bytes),
                available_cpu_millis: None,
                available_memory_bytes: None,
                cpu_pressure_some_avg10_basis_points: None,
                load_millis: None,
                gpu_available: false,
                display_available: false,
                current_execution_count: 0,
                maximum_execution_count: None,
                resource_ceiling: ResourceBudgetV1::default(),
                trusted_image_digests: Vec::new(),
                policy_hash: "test".into(),
            }),
        }
    }

    #[test]
    fn other_prelaunch_failures_keep_the_general_engine_error() {
        let error = local_environment_unavailable_for_disk(None);
        assert_eq!(
            error.message,
            "Docker Engine does not meet the local execution requirements"
        );
    }
}
