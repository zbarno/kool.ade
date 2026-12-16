use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureKind {
    RemoteDiverged,
    LeaseLost,
    ChangeConflict,
    NoImplementationChanges,
    ExternalPrerequisite,
    ProviderCapabilityMismatch,
    Harness,
    Verification,
    Git,
    Cancelled,
    InvalidSavedState,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecoveryDisposition {
    AutomaticRetry,
    AwaitCapabilityRefresh,
    ExplicitResume,
    UserAction,
    DoNotRetry,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Failure {
    pub kind: FailureKind,
    pub recovery: RecoveryDisposition,
    pub message: String,
    #[serde(default)]
    pub capability_refresh_binding: Option<crate::harness::CapabilityRefreshBindingV1>,
    #[serde(default)]
    pub capability_refresh_proof: Option<crate::harness::CapabilityRefreshProofV1>,
    #[serde(default)]
    pub resume_context: Option<String>,
    #[serde(default)]
    pub retry_after_unix_ms: Option<u64>,
    /// Number of bounded CLI discovery retries armed for this expired proof.
    #[serde(default)]
    pub capability_refresh_retries: u8,
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl Failure {
    pub fn new(
        kind: FailureKind,
        recovery: RecoveryDisposition,
        message: impl Into<String>,
    ) -> Self {
        Self {
            kind,
            recovery,
            message: message.into(),
            capability_refresh_binding: None,
            capability_refresh_proof: None,
            resume_context: None,
            retry_after_unix_ms: None,
            capability_refresh_retries: 0,
        }
    }

    pub fn awaiting_capability_refresh(
        message: impl Into<String>,
        binding: crate::harness::CapabilityRefreshBindingV1,
    ) -> Self {
        Self {
            kind: FailureKind::ProviderCapabilityMismatch,
            recovery: RecoveryDisposition::AwaitCapabilityRefresh,
            message: message.into(),
            capability_refresh_binding: Some(binding),
            capability_refresh_proof: None,
            resume_context: None,
            retry_after_unix_ms: Some(
                crate::persistence::harness_settings::current_unix_ms().saturating_add(5_000),
            ),
            capability_refresh_retries: 0,
        }
    }

    pub fn awaiting_capability_refresh_with_proof(
        message: impl Into<String>,
        binding: crate::harness::CapabilityRefreshBindingV1,
        proof: crate::harness::CapabilityRefreshProofV1,
    ) -> Self {
        let implementation_route = binding.role
            == crate::execution::contract::HarnessRole::Implementer
            && binding.work_category == crate::persistence::harness_settings::IMPLEMENTATION;
        let code_review_route = binding.role
            == crate::execution::contract::HarnessRole::CodeReviewer
            && binding.work_category == crate::persistence::harness_settings::QA;
        let repair_route = binding.role == crate::execution::contract::HarnessRole::RepairWorker
            && binding.work_category == crate::persistence::harness_settings::REPAIR;
        if !implementation_route && !code_review_route && !repair_route {
            return Self::new(
                FailureKind::ProviderCapabilityMismatch,
                RecoveryDisposition::UserAction,
                "The expired proof did not belong to a supported task route. Review the current route and explicitly resume the task.",
            );
        }
        let mut failure = Self::awaiting_capability_refresh(message, binding);
        failure.capability_refresh_proof = Some(proof);
        failure
    }

    pub fn other(message: impl Into<String>) -> Self {
        Self::new(
            FailureKind::Other,
            RecoveryDisposition::ExplicitResume,
            message,
        )
    }

    /// Convert a v0 queue's prose-only blocker into a durable decision type.
    pub fn from_legacy(message: String) -> Self {
        let lower = message.to_ascii_lowercase();
        let (kind, recovery) = if lower.contains("diverged before publication") {
            (
                FailureKind::RemoteDiverged,
                RecoveryDisposition::AutomaticRetry,
            )
        } else if lower.contains("no implementation changes relative to the starting commit") {
            (
                FailureKind::NoImplementationChanges,
                RecoveryDisposition::ExplicitResume,
            )
        } else {
            (FailureKind::Other, RecoveryDisposition::UserAction)
        };
        Self::new(kind, recovery, message)
    }

    pub fn from_error(error: &anyhow::Error) -> Self {
        if let Some(crate::error::AppError::ProviderCapabilityEvidenceExpired { binding, proof }) =
            error.downcast_ref::<crate::error::AppError>()
        {
            return Self::awaiting_capability_refresh_with_proof(
                "The selected CLI proof expired before provider dispatch. Refreshing eligibility; the unchanged bound route may resume after newer fresh proof arrives.",
                binding.as_ref().clone(),
                proof.as_ref().clone(),
            );
        }
        if let Some(crate::error::AppError::ProviderCapabilityMismatch { provider, missing }) =
            error.downcast_ref::<crate::error::AppError>()
        {
            return Self::new(
                FailureKind::ProviderCapabilityMismatch,
                RecoveryDisposition::UserAction,
                format!(
                    "{provider} is missing required capabilities: {}",
                    missing.join(", ")
                ),
            );
        }
        error
            .downcast_ref::<FailureCause>()
            .map(|cause| cause.0.clone())
            .unwrap_or_else(|| Self::other(format!("{error:#}")))
    }
}

#[derive(Debug)]
pub struct FailureCause(pub Failure);

impl fmt::Display for FailureCause {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0.message)
    }
}

impl std::error::Error for FailureCause {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_capability_mismatch_survives_task_failure_classification() {
        let app_error = crate::error::AppError::ProviderCapabilityMismatch {
            provider: "Fixture Provider".into(),
            missing: vec!["json output".into()],
        };
        let failure = Failure::from_error(&anyhow::Error::new(app_error));

        assert_eq!(failure.kind, FailureKind::ProviderCapabilityMismatch);
        assert_eq!(failure.recovery, RecoveryDisposition::UserAction);
        assert!(failure.message.contains("json output"));
    }

    #[test]
    fn typed_pre_dispatch_expiry_keeps_its_refresh_binding() {
        let binding = crate::harness::CapabilityRefreshBindingV1 {
            provider_id: "pi".into(),
            role: crate::execution::contract::HarnessRole::Implementer,
            work_category: "implementation".into(),
            selected_model: "worker-model".into(),
            requested_model: Some("worker-model".into()),
            observed_at_unix_ms: 42,
        };
        let proof = crate::harness::CapabilityRefreshProofV1 {
            cli_version: "1.0.0".into(),
            authentication_mode: crate::execution::contract::current_authentication_mode("pi"),
            profile_evidence_id: "profile-proof".into(),
        };
        let app_error = crate::error::AppError::ProviderCapabilityEvidenceExpired {
            binding: Box::new(binding.clone()),
            proof: Box::new(proof.clone()),
        };
        let failure = Failure::from_error(&anyhow::Error::new(app_error));

        assert_eq!(failure.kind, FailureKind::ProviderCapabilityMismatch);
        assert_eq!(
            failure.recovery,
            RecoveryDisposition::AwaitCapabilityRefresh
        );
        assert_eq!(failure.capability_refresh_binding, Some(binding));
        assert_eq!(failure.capability_refresh_proof, Some(proof));
    }
}
