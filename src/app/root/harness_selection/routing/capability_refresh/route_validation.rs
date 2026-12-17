use crate::app::root::harness_selection::routing::resolve::route_selection;
use crate::harness::{CapabilityRefreshBindingV1, CapabilityRefreshProofV1};
use crate::persistence::harness_settings::{HarnessSettings, WorkRoute};
use std::collections::BTreeMap;

pub(crate) fn capability_refresh_binding_matches_current_route(
    binding: &CapabilityRefreshBindingV1,
    expected_proof: Option<&CapabilityRefreshProofV1>,
    settings: &HarnessSettings,
    project_routes: &BTreeMap<String, WorkRoute>,
    task_routes: &BTreeMap<String, WorkRoute>,
) -> bool {
    let Some(proof) = expected_proof.filter(|proof| proof.is_valid()) else {
        return false;
    };
    let implementation_route = binding.role == crate::execution::contract::HarnessRole::Implementer
        && binding.work_category == crate::persistence::harness_settings::IMPLEMENTATION;
    let repair_route = binding.role == crate::execution::contract::HarnessRole::RepairWorker
        && binding.work_category == crate::persistence::harness_settings::REPAIR;
    let reviewer_route = binding.role == crate::execution::contract::HarnessRole::CodeReviewer
        && binding.work_category == crate::persistence::harness_settings::QA;
    if (!implementation_route && !repair_route && !reviewer_route)
        || proof.authentication_mode
            != crate::execution::contract::current_authentication_mode(&binding.provider_id)
    {
        return false;
    }
    let expected_profile = crate::execution::contract::profile_evidence_id_for_snapshot(
        &binding.provider_id,
        Some(&proof.cli_version),
        proof.authentication_mode,
        binding.role.harness_mode().profile(),
    );
    if proof.profile_evidence_id != expected_profile {
        return false;
    }
    let legacy = (std::env::var(crate::harness::CODEX_HARNESS_ENV).as_deref() == Ok("codex"))
        .then_some("codex");
    let (selected, route) = route_selection(
        settings,
        project_routes,
        Some(&binding.work_category),
        legacy,
        task_routes.get(&binding.work_category),
    );
    let provider = route.map(|route| route.harness.as_str()).or(selected);
    let requested_model = route
        .and_then(|route| route.model.as_deref())
        .filter(|model| !model.trim().is_empty());
    let detected = settings.discovered.get(&binding.provider_id);
    let resolved_model = requested_model.or_else(|| {
        detected
            .and_then(|entry| entry.default_model.as_deref())
            .filter(|model| !model.trim().is_empty())
    });
    if provider != Some(binding.provider_id.as_str())
        || requested_model != binding.requested_model.as_deref()
        || resolved_model != Some(binding.selected_model.as_str())
        || detected
            .and_then(|entry| entry.version.as_deref())
            .is_some_and(|version| version != proof.cli_version)
    {
        return false;
    }
    if (implementation_route || repair_route)
        && !detected.is_some_and(|entry| {
            entry.implementation_available
                && entry
                    .executable
                    .as_deref()
                    .is_some_and(|path| !path.trim().is_empty())
        })
    {
        return false;
    }
    if reviewer_route
        && !detected.is_some_and(|entry| {
            entry
                .executable
                .as_deref()
                .is_some_and(|path| !path.trim().is_empty())
        })
    {
        return false;
    }
    detected
        .and_then(|entry| entry.capability_snapshot.as_ref())
        .is_none_or(|_| current_proof_matches(binding, proof, settings))
}

pub(super) fn current_proof_matches(
    binding: &CapabilityRefreshBindingV1,
    expected: &CapabilityRefreshProofV1,
    settings: &HarnessSettings,
) -> bool {
    let Some(snapshot) = settings
        .discovered
        .get(&binding.provider_id)
        .and_then(|detected| detected.capability_snapshot.as_ref())
    else {
        return false;
    };
    let profile_id = match binding.role.harness_mode().profile() {
        crate::harness::ExecutionProfile::Manager => &snapshot.manager_profile_id,
        crate::harness::ExecutionProfile::Worker => &snapshot.worker_profile_id,
    };
    expected.cli_version == snapshot.cli_version.as_deref().unwrap_or_default()
        && expected.authentication_mode == snapshot.authentication_mode
        && expected.profile_evidence_id.as_str() == profile_id.as_str()
}
