use super::RoutedHarness;
use crate::harness::{AiHarness, PlanningRequest};
use std::time::{Duration, Instant};

mod readiness;

const READINESS_REFRESH_LEAD_MS: u64 = 60_000;
const EXPIRED_READINESS_WAIT: Duration = Duration::from_secs(180);
const READINESS_POLL_INTERVAL: Duration = Duration::from_millis(100);
const READINESS_PROGRESS_INTERVAL: Duration = Duration::from_secs(10);

impl RoutedHarness {
    pub(super) fn request_with_remaining_timeout(
        request: &PlanningRequest,
        started: Instant,
    ) -> Result<PlanningRequest, crate::error::AppError> {
        let mut dispatch = request.clone();
        dispatch.timeout = dispatch.timeout.saturating_sub(started.elapsed());
        if dispatch.timeout.is_zero() {
            return Err(crate::error::AppError::HarnessTimedOut {
                secs: request.timeout.as_secs(),
            });
        }
        Ok(dispatch)
    }

    pub(super) fn normalize_failure(
        &self,
        request: &PlanningRequest,
        error: crate::error::AppError,
    ) -> crate::error::AppError {
        crate::harness::normalize_provider_error(
            &self.harness_id,
            self.provenance().role,
            request,
            error,
        )
    }

    pub(super) fn ensure_mediated_implementation(
        &self,
        request: &PlanningRequest,
    ) -> Result<(), crate::error::AppError> {
        let started = Instant::now();
        crate::harness::require_application_implementation_boundary(&self.harness_id, request)?;
        self.validate_capability_evidence_since(request, started)
    }

    pub(super) fn validate_capability_evidence_since(
        &self,
        request: &PlanningRequest,
        started: Instant,
    ) -> Result<(), crate::error::AppError> {
        let mut provenance = self.provenance();
        let now = crate::persistence::harness_settings::current_unix_ms();
        let mut expires_at = provenance.capability_expires_at_unix_ms;
        if matches!(
            provenance.role,
            crate::execution::contract::HarnessRole::Implementer
                | crate::execution::contract::HarnessRole::RepairWorker
        ) && expires_at
            .is_some_and(|expires| expires.saturating_sub(now) <= READINESS_REFRESH_LEAD_MS)
        {
            // Discovery is app-owned and asynchronous. Asking before the
            // evidence expires lets long-running assignments keep their
            // existing provider call and task identity.
            crate::app::dialogs::request_cli_auto_refresh();
        }
        let expected = provenance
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
        let profile = provenance.role.harness_mode().profile();
        let authentication_mode = provenance.authentication_mode;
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
                    !id.is_empty() && provenance.profile_evidence_id.as_deref() == Some(id)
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
        if self.validate_current_route
            && matches!(
                provenance.role,
                crate::execution::contract::HarnessRole::Implementer
                    | crate::execution::contract::HarnessRole::RepairWorker
            )
        {
            match self.same_route_fresh_provenance(&provenance) {
                Ok(Some(refreshed)) => {
                    self.replace_provenance(refreshed.clone());
                    provenance = refreshed;
                    expires_at = provenance.capability_expires_at_unix_ms;
                }
                Ok(None) => {}
                Err(()) => {
                    return Err(crate::error::AppError::ProviderCapabilityMismatch {
                        provider: self.harness_id.clone(),
                        missing: vec!["the current project/task route or its authentication proof no longer matches this assignment".into()],
                    });
                }
            }
        }
        let expired = expires_at.is_some_and(|expires| {
            crate::persistence::harness_settings::current_unix_ms() > expires
        });
        if expired
            && self.validate_current_route
            && request.mode == crate::harness::ExecutionMode::Implementation
        {
            let implementation_or_repair = matches!(
                (provenance.role, provenance.work_category.as_deref()),
                (
                    crate::execution::contract::HarnessRole::Implementer,
                    Some(crate::persistence::harness_settings::IMPLEMENTATION)
                ) | (
                    crate::execution::contract::HarnessRole::RepairWorker,
                    Some(crate::persistence::harness_settings::REPAIR)
                )
            );
            if implementation_or_repair {
                let wait_budget =
                    EXPIRED_READINESS_WAIT.min(request.timeout.saturating_sub(started.elapsed()));
                match self.wait_for_same_fresh_readiness(request, wait_budget) {
                    Ok(true) => return Ok(()),
                    Ok(false) => {}
                    Err(error) => return Err(error),
                }
            }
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
                && provenance.role == crate::execution::contract::HarnessRole::CodeReviewer
                && provenance.work_category.as_deref()
                    == Some(crate::persistence::harness_settings::QA);
            if (request.mode == crate::harness::ExecutionMode::Implementation
                || code_review_dispatch)
                && let Some(mut binding) = self.capability_refresh_binding()
                && binding.is_valid()
                && let Some(proof) = provenance.capability_refresh_proof()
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
