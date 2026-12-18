use super::*;
use crate::execution::session::AuthorizationGenerationVerifier;

#[derive(Debug)]
pub(super) struct ObservedAuthorization {
    pub(super) claim: Arc<ClaimLeaseHandle>,
    pub(super) statuses: Arc<Mutex<Vec<Option<AttemptStatus>>>>,
    pub(super) first_dispatch:
        Arc<std::sync::OnceLock<crate::execution::backend::ExecutionHandleV1>>,
}

impl AuthorizationGenerationVerifier for ObservedAuthorization {
    fn generation(&self) -> String {
        self.claim.generation()
    }

    fn verify(&self, generation: &str) -> Result<(), crate::execution::errors::ExecutionError> {
        self.statuses.lock().unwrap().push(
            self.claim
                .execution_attempt_for_test()
                .map(|attempt| attempt.status),
        );
        <ClaimLeaseHandle as AuthorizationGenerationVerifier>::verify(&self.claim, generation)
    }

    fn begin_remote_attempt(
        &self,
        attempt_id: &str,
        worker_id: &str,
        worker_host_key_fingerprint: &str,
    ) -> Result<String, crate::execution::errors::ExecutionError> {
        self.claim
            .begin_remote_attempt(attempt_id, worker_id, worker_host_key_fingerprint)
    }

    fn mark_remote_attempt_started(
        &self,
        dispatch: &crate::execution::backend::ExecutionHandleV1,
        request: &crate::execution::contract::ExecutionRequestV1,
        workspace: &crate::execution::contract::WorkspaceRef,
        authorization_generation: &str,
    ) -> Result<(), crate::execution::errors::ExecutionError> {
        self.claim.mark_remote_attempt_started(
            dispatch,
            request,
            workspace,
            authorization_generation,
        )?;
        self.first_dispatch.get_or_init(|| dispatch.clone());
        Ok(())
    }

    fn finish_remote_attempt(&self) -> Result<(), crate::execution::errors::ExecutionError> {
        self.claim.finish_remote_attempt()
    }

    fn confirm_remote_attempt_lost(&self) -> Result<(), crate::execution::errors::ExecutionError> {
        self.claim.confirm_remote_attempt_lost()
    }
}
