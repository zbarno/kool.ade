use super::wrappers::{ImplementationQaHarness, UnavailableHarness};
use crate::harness::AiHarness;

mod capability_refresh;
mod resolve;
pub(crate) use capability_refresh::{
    CapabilityRefreshRouteState, capability_refresh_binding_matches_current_route,
    capability_refresh_route_state, capability_refresh_route_state_with_proof,
    capability_refresh_route_state_with_retry,
};
pub(crate) use resolve::{has_selected_route_for_project_task, selected_harness_route};

pub(crate) fn configured_harness_for_project(
    override_harness: &mut Option<Box<dyn AiHarness>>,
    work_type: Option<&str>,
    project_routes: &std::collections::BTreeMap<
        String,
        crate::persistence::harness_settings::WorkRoute,
    >,
) -> Box<dyn AiHarness> {
    configured_harness_for_project_task(
        override_harness,
        work_type,
        project_routes,
        &Default::default(),
    )
}

#[cfg(test)]
pub(crate) fn configured_harness_for_task(
    override_harness: &mut Option<Box<dyn AiHarness>>,
    work_type: Option<&str>,
    task_routes: &std::collections::BTreeMap<
        String,
        crate::persistence::harness_settings::WorkRoute,
    >,
) -> Box<dyn AiHarness> {
    configured_harness_for_project_task(
        override_harness,
        work_type,
        &std::collections::BTreeMap::new(),
        task_routes,
    )
}

pub(crate) fn configured_harness_for_project_task(
    override_harness: &mut Option<Box<dyn AiHarness>>,
    work_type: Option<&str>,
    project_routes: &std::collections::BTreeMap<
        String,
        crate::persistence::harness_settings::WorkRoute,
    >,
    task_routes: &std::collections::BTreeMap<
        String,
        crate::persistence::harness_settings::WorkRoute,
    >,
) -> Box<dyn AiHarness> {
    if let Some(harness) = override_harness.take() {
        return harness;
    }
    let settings = crate::persistence::harness_settings::load().0;
    if work_type == Some(crate::persistence::harness_settings::MANAGER)
        && task_routes.contains_key(crate::persistence::harness_settings::MANAGER)
    {
        return Box::new(UnavailableHarness::guidance(
            "Kool.ad/e Manager is application-routed and cannot be overridden by a task".into(),
        ));
    }
    let legacy = (std::env::var(crate::harness::CODEX_HARNESS_ENV).as_deref() == Ok("codex"))
        .then_some("codex");
    // Uncategoried turns use the general planning route before the legacy
    // implementation route fallback.
    let task_route = work_type
        .and_then(|category| task_routes.get(category))
        .or_else(|| {
            work_type
                .is_none()
                .then(|| {
                    task_routes
                        .get(crate::persistence::harness_settings::PLANNING)
                        .or_else(|| {
                            task_routes.get(crate::persistence::harness_settings::IMPLEMENTATION)
                        })
                })
                .flatten()
        });
    let harness = routed_harness(&settings, project_routes, work_type, legacy, task_route);
    if work_type == Some(crate::persistence::harness_settings::IMPLEMENTATION) {
        let qa = routed_harness(
            &settings,
            project_routes,
            Some(crate::persistence::harness_settings::QA),
            legacy,
            task_routes.get(crate::persistence::harness_settings::QA),
        );
        let repair = (task_routes.contains_key(crate::persistence::harness_settings::REPAIR)
            || project_routes.contains_key(crate::persistence::harness_settings::REPAIR)
            || settings
                .work_routes
                .contains_key(crate::persistence::harness_settings::REPAIR))
        .then(|| {
            routed_harness(
                &settings,
                project_routes,
                Some(crate::persistence::harness_settings::REPAIR),
                legacy,
                task_routes.get(crate::persistence::harness_settings::REPAIR),
            )
        });
        Box::new(ImplementationQaHarness {
            implementation: harness,
            qa,
            repair,
        })
    } else {
        harness
    }
}

/// Resolve a project's selected provider route using the same precedence as
/// provider construction. Manager uses this for a read-only readiness snapshot
/// and never starts an additional provider probe.
pub(super) fn routed_harness<'a>(
    settings: &'a crate::persistence::harness_settings::HarnessSettings,
    project_routes: &'a std::collections::BTreeMap<
        String,
        crate::persistence::harness_settings::WorkRoute,
    >,
    work_type: Option<&'a str>,
    legacy: Option<&'a str>,
    task_route: Option<&'a crate::persistence::harness_settings::WorkRoute>,
) -> Box<dyn AiHarness> {
    resolve::routed_harness(
        settings,
        project_routes,
        work_type,
        legacy,
        task_route,
        resolve::RefreshPolicy::Request,
    )
}

pub(super) fn route_selection<'a>(
    settings: &'a crate::persistence::harness_settings::HarnessSettings,
    project_routes: &'a std::collections::BTreeMap<
        String,
        crate::persistence::harness_settings::WorkRoute,
    >,
    work_type: Option<&'a str>,
    legacy: Option<&'a str>,
    task_route: Option<&'a crate::persistence::harness_settings::WorkRoute>,
) -> (
    Option<&'a str>,
    Option<&'a crate::persistence::harness_settings::WorkRoute>,
) {
    resolve::route_selection(settings, project_routes, work_type, legacy, task_route)
}

pub(super) fn resolve(selected: Option<&str>) -> Box<dyn AiHarness> {
    resolve::resolve(selected)
}
