use super::RoutedHarness;
use crate::harness::{AiHarness, PlanningRequest};

impl RoutedHarness {
    pub(super) fn normalize_failure(
        &self,
        request: &PlanningRequest,
        error: crate::error::AppError,
    ) -> crate::error::AppError {
        crate::harness::normalize_provider_error(
            &self.harness_id,
            self.provenance.role,
            request,
            error,
        )
    }

    pub(super) fn ensure_mediated_implementation(
        &self,
        request: &PlanningRequest,
    ) -> Result<(), crate::error::AppError> {
        crate::harness::require_application_implementation_boundary(&self.harness_id, request)?;
        self.validate_capability_evidence(request)
    }

    pub(super) fn validate_capability_evidence(
        &self,
        request: &PlanningRequest,
    ) -> Result<(), crate::error::AppError> {
        let expires_at = self.provenance.capability_expires_at_unix_ms;
        let expired = expires_at.is_some_and(|expires| {
            crate::persistence::harness_settings::current_unix_ms() > expires
        });
        let expected = self
            .provenance
            .cli_version
            .as_deref()
            .filter(|version| !version.trim().is_empty());
        if expected.is_none() {
            crate::app::dialogs::request_cli_auto_refresh();
            return Err(crate::error::AppError::ProviderCapabilityMismatch {
                provider: self.harness_id.clone(),
                missing: vec!["current CLI version and role-profile evidence (eligibility refresh requested; Resume implementation after it completes)".into()],
            });
        }
        let profile = self.provenance.role.harness_mode().profile();
        let authentication_mode = self.provenance.authentication_mode;
        let expected_profile = authentication_mode.map(|mode| {
            crate::execution::contract::profile_evidence_id_for_snapshot(
                &self.harness_id,
                expected,
                mode,
                profile,
            )
        });
        let profile_is_current = authentication_mode.is_some_and(|mode| {
            mode != crate::execution::contract::AuthenticationModeV1::Unknown
                && mode == crate::execution::contract::current_authentication_mode(&self.harness_id)
                && expected_profile.as_deref().is_some_and(|id| {
                    !id.is_empty() && self.provenance.profile_evidence_id.as_deref() == Some(id)
                })
        });
        if !profile_is_current {
            crate::app::dialogs::request_cli_auto_refresh();
            return Err(crate::error::AppError::ProviderCapabilityMismatch {
                provider: self.harness_id.clone(),
                missing: vec!["current CLI authentication and role-profile evidence (eligibility refresh requested; Resume implementation after it completes)".into()],
            });
        }
        let actual = match self.inner.check_available() {
            Ok(version) => version,
            Err(error) => {
                crate::app::dialogs::request_cli_auto_refresh();
                return Err(error);
            }
        };
        if expected != Some(actual.trim()) {
            crate::app::dialogs::request_cli_auto_refresh();
            return Err(crate::error::AppError::ProviderCapabilityMismatch {
                provider: self.harness_id.clone(),
                missing: vec!["current CLI version and role-profile evidence (eligibility refresh requested; Resume implementation after it completes)".into()],
            });
        }
        if expired {
            let code_review_dispatch = request.mode
                == crate::harness::ExecutionMode::ReadOnlyAnalysis
                && request.telemetry_phase.as_deref() == Some("independent_code_review")
                && request.prompt_manifest.as_ref().is_some_and(|manifest| {
                    crate::harness::prompt_catalog::validate_prompt_manifest(manifest)
                        == Ok(crate::harness::prompt_catalog::PromptRole::CodeReviewer)
                })
                && request.review_identity.is_some()
                && crate::harness::validate_review_invocation(request).is_ok()
                && self.provenance.role == crate::execution::contract::HarnessRole::CodeReviewer
                && self.provenance.work_category.as_deref()
                    == Some(crate::persistence::harness_settings::QA);
            if (request.mode == crate::harness::ExecutionMode::Implementation
                || code_review_dispatch)
                && let Some(mut binding) = self.capability_refresh_binding()
                && binding.is_valid()
                && let Some(proof) = self.provenance.capability_refresh_proof()
            {
                binding.observed_at_unix_ms = expires_at
                    .expect("expired evidence has an expiry")
                    .saturating_sub(crate::persistence::harness_settings::DISCOVERY_FRESHNESS_MS);
                crate::app::dialogs::request_cli_auto_refresh();
                return Err(crate::error::AppError::ProviderCapabilityEvidenceExpired {
                    binding: Box::new(binding),
                    proof: Box::new(proof),
                });
            }
            crate::app::dialogs::request_cli_auto_refresh();
            return Err(crate::error::AppError::ProviderCapabilityMismatch {
                provider: self.harness_id.clone(),
                missing: vec!["expired CLI version and role-profile evidence (eligibility refresh requested; Resume implementation after it completes)".into()],
            });
        }
        if expires_at.is_none() {
            crate::app::dialogs::request_cli_auto_refresh();
            return Err(crate::error::AppError::ProviderCapabilityMismatch {
                provider: self.harness_id.clone(),
                missing: vec!["current CLI version and role-profile evidence (eligibility refresh requested; Resume implementation after it completes)".into()],
            });
        }
        Ok(())
    }
}
