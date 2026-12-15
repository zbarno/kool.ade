use super::{
    ExecutionError, ExecutionPolicyV1, ExecutionRequestV1, ExecutionSession, RequestParameters,
    internal_error, now_unix_ms, policy_error, rust_build,
};
use std::collections::BTreeSet;

impl ExecutionSession {
    pub(super) fn request(
        &self,
        parameters: RequestParameters,
    ) -> Result<ExecutionRequestV1, ExecutionError> {
        let RequestParameters {
            argv,
            stdin,
            working_directory_relative,
            environment_allowlist,
            timeout,
            request_sequence,
            cancellation_generation,
            policy_override,
            artifact_paths,
        } = parameters;
        let allowed_service_ports = BTreeSet::new();
        let request_resources = rust_build::resources_for_request(
            &self.resources,
            self.local_rust_build_resources.as_ref(),
            &argv,
            stdin.as_deref(),
            self.mode,
            policy_override.is_none(),
        );
        let mut policy = match policy_override {
            Some(policy) => policy,
            None => {
                let policy = ExecutionPolicyV1::for_mode(
                    self.mode,
                    request_resources.clone(),
                    allowed_service_ports.clone(),
                )
                .map_err(|_| policy_error("Execution mode does not permit this command"))?;
                policy.without_scoped_workspace_write()
            }
        };
        if !artifact_paths.is_empty() {
            policy = policy
                .with_artifact_paths(artifact_paths)
                .map_err(|_| policy_error("Requested artifact paths are outside policy limits"))?;
        }
        let request = ExecutionRequestV1 {
            schema_version: 1,
            execution_id: uuid::Uuid::new_v4().hyphenated().to_string(),
            authorization_generation: self.authorization_generation.clone(),
            project_id: self.workspace.project_id.clone(),
            task_id: self.workspace.task_id.clone(),
            target: self.target.clone(),
            controller_target_id: None,
            private_files_attached: false,
            workspace: self.workspace.clone(),
            destination_sha: self.destination_sha.clone(),
            mode: self.mode,
            image_digest: self.selected_image_digest()?,
            argv,
            working_directory_relative,
            stdin,
            environment_allowlist,
            resource_budget: request_resources.clone(),
            deadline_unix_ms: now_unix_ms()
                .saturating_add(timeout.as_millis().min(u64::MAX as u128) as u64),
            allowed_service_ports,
            broker_capability_ids: BTreeSet::new(),
            dependency_cache_refs: self
                .dependency_cache_refs
                .lock()
                .map_err(|_| internal_error())?
                .clone(),
            cancellation_generation,
            request_sequence,
            policy,
        };
        request.validate_at(now_unix_ms()).map_err(|error| {
            policy_error(&format!("Execution request failed validation: {error:#}"))
        })?;
        Ok(request)
    }
}
