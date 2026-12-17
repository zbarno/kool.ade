use super::super::RoutedHarness;
use crate::harness::PlanningRequest;
use std::time::{Duration, Instant};

impl RoutedHarness {
    pub(super) fn wait_for_same_fresh_readiness(
        &self,
        request: &PlanningRequest,
        timeout: Duration,
    ) -> Result<bool, crate::error::AppError> {
        let provenance = self.provenance();
        if request.cancel.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(crate::error::AppError::HarnessFailed {
                reason: "readiness refresh cancelled before provider dispatch".into(),
                stderr_tail: String::new(),
            });
        }
        if provenance.capability_expires_at_unix_ms.is_none() {
            return Ok(false);
        }
        crate::app::dialogs::request_cli_auto_refresh();
        // The coordinator keeps `requested` true until it installs the worker,
        // so this observes both the queued request and the running sweep.
        if !crate::app::dialogs::cli_auto_refresh_in_flight() {
            return Ok(false);
        }
        let _ = request.progress_tx.send(crate::harness::LiveProgress {
            activity: Some("Refreshing the selected CLI readiness for this assignment…".into()),
            ..Default::default()
        });
        let deadline = Instant::now() + timeout;
        let mut last_progress = Instant::now();
        loop {
            if request.cancel.load(std::sync::atomic::Ordering::SeqCst) {
                return Err(crate::error::AppError::HarnessFailed {
                    reason: "readiness refresh cancelled before provider dispatch".into(),
                    stderr_tail: String::new(),
                });
            }
            match self.same_route_fresh_provenance(&provenance) {
                Ok(Some(refreshed)) => {
                    self.replace_provenance(refreshed);
                    return Ok(true);
                }
                Err(()) => {
                    return Err(crate::error::AppError::ProviderCapabilityMismatch {
                        provider: self.harness_id.clone(),
                        missing: vec!["the current project/task route or its authentication proof no longer matches this assignment".into()],
                    });
                }
                Ok(None) => {}
            }
            if Instant::now() >= deadline {
                return Ok(false);
            }
            if last_progress.elapsed() >= super::READINESS_PROGRESS_INTERVAL {
                let _ = request.progress_tx.send(crate::harness::LiveProgress {
                    activity: Some(
                        "Refreshing the selected CLI readiness for this assignment…".into(),
                    ),
                    ..Default::default()
                });
                last_progress = Instant::now();
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Ok(false);
            }
            std::thread::sleep(super::READINESS_POLL_INTERVAL.min(remaining));
        }
    }

    pub(super) fn same_route_fresh_provenance(
        &self,
        provenance: &crate::harness::HarnessRouteProvenance,
    ) -> Result<Option<crate::harness::HarnessRouteProvenance>, ()> {
        let binding = crate::harness::CapabilityRefreshBindingV1 {
            provider_id: provenance.provider_id.clone(),
            role: provenance.role,
            work_category: provenance.work_category.clone().ok_or(())?,
            selected_model: provenance.selected_model.clone().ok_or(())?,
            requested_model: provenance.requested_model.clone(),
            observed_at_unix_ms: provenance
                .capability_expires_at_unix_ms
                .unwrap_or_default()
                .saturating_sub(crate::persistence::harness_settings::DISCOVERY_FRESHNESS_MS),
        };
        let proof = provenance.capability_refresh_proof().ok_or(())?;
        let (settings, diagnostic) = crate::persistence::harness_settings::load();
        if diagnostic.is_some()
            || !crate::app::root::harness_selection::capability_refresh_binding_matches_current_route(
                &binding,
                Some(&proof),
                &settings,
                &self.project_routes,
                &self.task_routes,
            )
        {
            return Err(());
        }
        let now = crate::persistence::harness_settings::current_unix_ms();
        let detected = settings.discovered.get(&binding.provider_id).ok_or(())?;
        let snapshot = detected.capability_snapshot.as_ref().ok_or(())?;
        let reviewer_route = binding.role == crate::execution::contract::HarnessRole::CodeReviewer
            && binding.work_category == crate::persistence::harness_settings::QA;
        if !detected.is_fresh_at(now) {
            return Ok(None);
        }
        if !detected.has_current_authenticated_capability(&binding.provider_id, now)
            || !detected.supports_role_at(binding.role, now)
            || !detected.has_verified_model_at(&binding.provider_id, &binding.selected_model, now)
            || (!reviewer_route && !detected.implementation_available)
            || detected.executable.as_deref().is_none_or(str::is_empty)
        {
            return Err(());
        }
        let previous_checked_at = provenance
            .capability_expires_at_unix_ms
            .unwrap_or_default()
            .saturating_sub(crate::persistence::harness_settings::DISCOVERY_FRESHNESS_MS);
        let newer_proof = snapshot.probe_id
            != provenance
                .capability_probe_id
                .as_deref()
                .unwrap_or_default()
            && detected.checked_at_unix_ms > previous_checked_at;
        if !newer_proof {
            return Ok(None);
        }
        let profile_evidence_id = match binding.role.harness_mode().profile() {
            crate::harness::ExecutionProfile::Manager => snapshot.manager_profile_id.clone(),
            crate::harness::ExecutionProfile::Worker => snapshot.worker_profile_id.clone(),
        };
        Ok(Some(crate::harness::HarnessRouteProvenance {
            provider_id: binding.provider_id.clone(),
            role: binding.role,
            work_category: Some(binding.work_category.clone()),
            selected_model: Some(binding.selected_model.clone()),
            requested_model: binding.requested_model.clone(),
            capability_probe_id: Some(snapshot.probe_id.clone()),
            capability_generation: Some(snapshot.probe_sequence),
            authentication_mode: Some(snapshot.authentication_mode),
            profile_evidence_id: Some(profile_evidence_id),
            cli_version: Some(proof.cli_version.clone()),
            capability_expires_at_unix_ms: Some(
                detected
                    .checked_at_unix_ms
                    .saturating_add(crate::persistence::harness_settings::DISCOVERY_FRESHNESS_MS),
            ),
        }))
    }
}
