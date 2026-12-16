use super::resolve::RefreshPolicy;
use super::*;
mod route_validation;
pub(crate) use route_validation::capability_refresh_binding_matches_current_route;
use route_validation::current_proof_matches;

pub(super) fn stale_binding(
    settings: &crate::persistence::harness_settings::HarnessSettings,
    harness_id: &str,
    role: crate::execution::contract::HarnessRole,
    category: &str,
    requested_model: Option<&str>,
) -> Option<crate::harness::CapabilityRefreshBindingV1> {
    let selected_model = requested_model.or_else(|| {
        settings
            .discovered
            .get(harness_id)
            .and_then(|entry| entry.default_model.as_deref())
            .filter(|model| !model.trim().is_empty())
    })?;
    Some(crate::harness::CapabilityRefreshBindingV1 {
        provider_id: harness_id.to_owned(),
        role,
        work_category: category.to_owned(),
        selected_model: selected_model.to_owned(),
        requested_model: requested_model.map(str::to_owned),
        observed_at_unix_ms: settings
            .discovered
            .get(harness_id)
            .map_or(0, |entry| entry.checked_at_unix_ms),
    })
}

pub(super) fn refreshing_harness(
    detected: Option<&crate::persistence::harness_settings::DetectedHarness>,
    harness_id: &str,
    now: u64,
    binding: Option<crate::harness::CapabilityRefreshBindingV1>,
    refresh_policy: RefreshPolicy,
) -> Option<UnavailableHarness> {
    let stale_profile = detected
        .and_then(|entry| entry.capability_snapshot.as_ref())
        .is_none_or(|snapshot| !snapshot.profile_evidence_is_current());
    let stale_discovery = !detected.is_some_and(|entry| entry.is_fresh_at(now));
    if !stale_profile && !stale_discovery {
        return None;
    }
    if refresh_policy == RefreshPolicy::Request {
        crate::app::dialogs::request_cli_auto_refresh();
    }
    let message = if stale_profile {
        format!(
            "CLI {harness_id} role profile or authentication source changed. Kool.ad/e is refreshing its eligibility evidence; retry when verification completes."
        )
    } else {
        format!(
            "CLI {harness_id} is being reverified automatically. Retry shortly if it does not resume; unverified execution remains blocked."
        )
    };
    Some(match binding.filter(|binding| binding.is_valid()) {
        Some(binding) => UnavailableHarness::refreshing(message, binding),
        None => UnavailableHarness::guidance(message),
    })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum CapabilityRefreshRouteState {
    Ready,
    Pending,
    Failed,
    RouteChanged,
    EvidenceChanged,
}

pub(crate) fn capability_refresh_route_state(
    binding: &crate::harness::CapabilityRefreshBindingV1,
    project_routes: &std::collections::BTreeMap<
        String,
        crate::persistence::harness_settings::WorkRoute,
    >,
    task_routes: &std::collections::BTreeMap<
        String,
        crate::persistence::harness_settings::WorkRoute,
    >,
) -> CapabilityRefreshRouteState {
    capability_refresh_route_state_with_proof(binding, None, project_routes, task_routes)
}

pub(crate) fn capability_refresh_route_state_with_proof(
    binding: &crate::harness::CapabilityRefreshBindingV1,
    expected_proof: Option<&crate::harness::CapabilityRefreshProofV1>,
    project_routes: &std::collections::BTreeMap<
        String,
        crate::persistence::harness_settings::WorkRoute,
    >,
    task_routes: &std::collections::BTreeMap<
        String,
        crate::persistence::harness_settings::WorkRoute,
    >,
) -> CapabilityRefreshRouteState {
    capability_refresh_route_state_with_retry(
        binding,
        expected_proof,
        false,
        project_routes,
        task_routes,
    )
}

pub(crate) fn capability_refresh_route_state_with_retry(
    binding: &crate::harness::CapabilityRefreshBindingV1,
    expected_proof: Option<&crate::harness::CapabilityRefreshProofV1>,
    retry_armed: bool,
    project_routes: &std::collections::BTreeMap<
        String,
        crate::persistence::harness_settings::WorkRoute,
    >,
    task_routes: &std::collections::BTreeMap<
        String,
        crate::persistence::harness_settings::WorkRoute,
    >,
) -> CapabilityRefreshRouteState {
    let refresh_pending = crate::app::dialogs::cli_auto_refresh_in_flight();
    let reviewer_role = binding.role == crate::execution::contract::HarnessRole::CodeReviewer;
    if !binding.is_valid()
        || (reviewer_role
            && (binding.work_category != crate::persistence::harness_settings::QA
                || !expected_proof.is_some_and(|proof| proof.is_valid())))
        || (expected_proof.is_some()
            && !((binding.work_category == crate::persistence::harness_settings::IMPLEMENTATION
                && binding.role == crate::execution::contract::HarnessRole::Implementer)
                || (binding.work_category == crate::persistence::harness_settings::REPAIR
                    && binding.role == crate::execution::contract::HarnessRole::RepairWorker)
                || (binding.work_category == crate::persistence::harness_settings::QA
                    && binding.role == crate::execution::contract::HarnessRole::CodeReviewer)))
    {
        return CapabilityRefreshRouteState::Failed;
    }
    let (settings, load_diagnostic) = crate::persistence::harness_settings::load();
    if retry_armed
        && refresh_pending
        && load_diagnostic.is_none()
        && capability_refresh_binding_matches_current_route(
            binding,
            expected_proof,
            &settings,
            project_routes,
            task_routes,
        )
    {
        return CapabilityRefreshRouteState::Pending;
    }
    let route = task_routes.get(&binding.work_category);
    let legacy = (std::env::var(crate::harness::CODEX_HARNESS_ENV).as_deref() == Ok("codex"))
        .then_some("codex");
    let harness = super::resolve::routed_harness(
        &settings,
        project_routes,
        Some(&binding.work_category),
        legacy,
        route,
        RefreshPolicy::StatusOnly,
    );
    let current_binding = harness.capability_refresh_binding();
    let refreshed = settings
        .discovered
        .get(&binding.provider_id)
        .is_some_and(|entry| entry.checked_at_unix_ms > binding.observed_at_unix_ms);
    if harness.route_blocker().is_none()
        && current_binding
            .as_ref()
            .is_some_and(|current| current.same_route(binding))
    {
        return if refreshed {
            if expected_proof
                .is_some_and(|expected| !current_proof_matches(binding, expected, &settings))
            {
                CapabilityRefreshRouteState::EvidenceChanged
            } else {
                CapabilityRefreshRouteState::Ready
            }
        } else if expected_proof.is_none()
            && binding.role == crate::execution::contract::HarnessRole::Manager
            && binding.work_category == crate::persistence::harness_settings::MANAGER
        {
            // Manager checkpoints persist route identity but do not carry the
            // implementation capability proof. Preserve replay on the same
            // ready route; implementation recoveries still require discovery
            // newer than their saved binding.
            CapabilityRefreshRouteState::Ready
        } else if refresh_pending {
            CapabilityRefreshRouteState::Pending
        } else {
            CapabilityRefreshRouteState::Failed
        };
    }
    if current_binding
        .as_ref()
        .is_some_and(|current| !current.same_route(binding))
    {
        return CapabilityRefreshRouteState::RouteChanged;
    }
    if refreshed || !refresh_pending {
        CapabilityRefreshRouteState::Failed
    } else {
        CapabilityRefreshRouteState::Pending
    }
}
