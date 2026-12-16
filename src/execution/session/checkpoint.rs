use super::{
    ExecutionError, ExecutionModeV1, ExecutionPolicyV1, ExecutionSession, internal_error,
    policy_error,
};
use std::collections::BTreeSet;

impl ExecutionSession {
    pub(crate) fn verify_current_authorization(&self) -> Result<(), ExecutionError> {
        self.verify_authorization()
    }

    pub(crate) fn verification_checkpoint_identity(
        &self,
        script: &str,
    ) -> Result<String, ExecutionError> {
        let argv = ["sh".to_owned(), "-s".to_owned()];
        let request_resources = super::rust_build::resources_for_request(
            &self.resources,
            self.local_rust_build_resources.as_ref(),
            &argv,
            Some(script),
            ExecutionModeV1::Verification,
            true,
        );
        let policy = ExecutionPolicyV1::for_mode(
            ExecutionModeV1::Verification,
            request_resources.clone(),
            BTreeSet::new(),
        )
        .map_err(|_| policy_error("Verification mode has no approved execution policy"))?
        .without_scoped_workspace_write();
        let dependencies = self
            .dependency_cache_refs
            .lock()
            .map_err(|_| internal_error())?
            .clone();
        let runtime_provenance = self.runtime_provenance.as_ref().map(|provenance| {
            serde_json::json!({
                "recipe_digest": &provenance.recipe_digest,
                "binding_digest": &provenance.binding_digest,
            })
        });
        let local_rust_build_resources =
            self.local_rust_build_resources.as_ref().map(|resources| {
                serde_json::json!({
                    "budget": &resources.budget,
                    "verification_swap_bytes": resources.verification_swap_bytes,
                    "lib_test_swap_bytes": resources.lib_test_swap_bytes,
                })
            });
        let identity = serde_json::json!({
            "image_digest": self.selected_image_digest()?,
            "workspace": &self.workspace,
            "destination_sha": &self.destination_sha,
            "dependencies": dependencies,
            "policy": policy,
            "mode": ExecutionModeV1::Verification,
            "resources": &self.resources,
            "effective_request_resources": request_resources,
            "cargo_net_offline": true,
            "local_rust_build_resources": local_rust_build_resources,
            "runtime_provenance": runtime_provenance,
        });
        serde_json::to_string(&identity).map_err(|_| internal_error())
    }

    /// Build the cache comparison identity while preserving the full identity
    /// above for execution and receipt provenance. Only the caller can request
    /// destination-independent reuse, after checking the verification scope.
    pub(crate) fn verification_checkpoint_reuse_identity(
        &self,
        script: &str,
        isolated_local_rust_gate: bool,
    ) -> Result<String, ExecutionError> {
        let identity = self.verification_checkpoint_identity(script)?;
        if !isolated_local_rust_gate
            || self.target.location != crate::execution::contract::TargetLocation::Local
            || self.mode != ExecutionModeV1::Verification
        {
            return Ok(identity);
        }
        let mut value: serde_json::Value =
            serde_json::from_str(&identity).map_err(|_| internal_error())?;
        let Some(destination_sha) = value["destination_sha"].as_str() else {
            return Ok(identity);
        };
        if !crate::execution::contract::is_valid_sha(destination_sha) {
            return Ok(identity);
        }
        if let Some(object) = value.as_object_mut() {
            object.remove("destination_sha");
        }
        serde_json::to_string(&value).map_err(|_| internal_error())
    }
}
