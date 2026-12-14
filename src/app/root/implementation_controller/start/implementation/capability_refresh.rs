use crate::{app::session::Project, core::implementation::Failure, harness::AiHarness};

pub(super) fn pending_override(harness: Option<&dyn AiHarness>) -> Option<Failure> {
    let harness = harness?;
    Some(Failure::awaiting_capability_refresh(
        harness.route_blocker()?,
        harness.capability_refresh_binding()?,
    ))
}

pub(super) fn pending_route(harness: &dyn AiHarness) -> Option<Failure> {
    Some(Failure::awaiting_capability_refresh(
        harness.route_blocker()?,
        harness.capability_refresh_binding()?,
    ))
}

pub(super) fn select_for_ticket(
    project: &mut Project,
    ticket: &str,
    cached: &mut Option<Box<dyn AiHarness>>,
    manual: bool,
) -> Option<Box<dyn AiHarness>> {
    let saved_refresh = (!manual)
        .then(|| project.queue.blocked.get(ticket))
        .flatten()
        .filter(|failure| {
            failure.recovery
                == crate::core::implementation::RecoveryDisposition::AwaitCapabilityRefresh
        })
        .cloned();
    if saved_refresh.is_none()
        && let Some(failure) = pending_override(cached.as_deref())
    {
        persist(project, ticket, failure);
        return None;
    }
    let routes = project
        .task_documents
        .iter()
        .find(|document| document.path == ticket)
        .and_then(|document| document.metadata.as_ref())
        .map(|metadata| metadata.routing_overrides.clone())
        .unwrap_or_default();
    let harness = crate::app::root::harness_selection::configured_harness_for_project_task(
        cached,
        Some(crate::persistence::harness_settings::IMPLEMENTATION),
        &project.state.harness_routes.routes,
        &routes,
    );
    if let Some(mut failure) = saved_refresh {
        match validate_saved_refresh(project, &failure, harness.as_ref(), &routes) {
            SavedRefreshState::Ready => {}
            SavedRefreshState::Pending => {
                failure.retry_after_unix_ms = Some(
                    crate::persistence::harness_settings::current_unix_ms().saturating_add(5_000),
                );
                persist(project, ticket, failure);
                return None;
            }
            SavedRefreshState::Rejected(message) => {
                failure.recovery = crate::core::implementation::RecoveryDisposition::UserAction;
                failure.retry_after_unix_ms = None;
                failure.message = message.into();
                persist(project, ticket, failure);
                return None;
            }
        }
        return Some(harness);
    }
    if let Some(failure) = pending_route(harness.as_ref()) {
        persist(project, ticket, failure);
        return None;
    }
    Some(harness)
}

enum SavedRefreshState {
    Ready,
    Pending,
    Rejected(&'static str),
}

fn validate_saved_refresh(
    project: &Project,
    failure: &Failure,
    harness: &dyn AiHarness,
    task_routes: &std::collections::BTreeMap<
        String,
        crate::persistence::harness_settings::WorkRoute,
    >,
) -> SavedRefreshState {
    let Some(binding) = failure.capability_refresh_binding.as_ref() else {
        return SavedRefreshState::Rejected(
            "Saved capability-refresh route identity is missing. Review the current route and explicitly resume the task.",
        );
    };
    let route_state =
        crate::app::root::harness_selection::capability_refresh_route_state_with_proof(
            binding,
            failure.capability_refresh_proof.as_ref(),
            &project.state.harness_routes.routes,
            task_routes,
        );
    match route_state {
        crate::app::root::harness_selection::CapabilityRefreshRouteState::Pending => {
            return SavedRefreshState::Pending;
        }
        crate::app::root::harness_selection::CapabilityRefreshRouteState::Ready => {}
        crate::app::root::harness_selection::CapabilityRefreshRouteState::RouteChanged => {
            return SavedRefreshState::Rejected(
                "The capability-refresh route changed while waiting for capacity. Review the current route and explicitly resume the task.",
            );
        }
        crate::app::root::harness_selection::CapabilityRefreshRouteState::EvidenceChanged => {
            return SavedRefreshState::Rejected(
                "The CLI version or authentication evidence changed while waiting for capacity. Review the current route and explicitly resume the task.",
            );
        }
        crate::app::root::harness_selection::CapabilityRefreshRouteState::Failed => {
            return SavedRefreshState::Rejected(
                "Fresh capability evidence for the saved route is unavailable. Review the provider diagnostic and explicitly resume the task.",
            );
        }
    }
    let same_route = harness
        .capability_refresh_binding()
        .as_ref()
        .is_some_and(|selected| selected.same_route(binding));
    let same_proof = failure
        .capability_refresh_proof
        .as_ref()
        .is_none_or(|expected| harness.capability_refresh_proof().as_ref() == Some(expected));
    if harness.route_blocker().is_none() && same_route && same_proof {
        SavedRefreshState::Ready
    } else {
        SavedRefreshState::Rejected(
            "The selected harness no longer matches the refreshed route proof. Review the current route and explicitly resume the task.",
        )
    }
}

pub(super) fn persist(project: &mut Project, ticket: &str, failure: Failure) {
    project.queue.last_error = failure.message.clone();
    project.queue.in_flight.remove(ticket);
    project.queue.blocked.insert(ticket.to_owned(), failure);
    if let Err(error) = project.queue.save(&project.state.planning_store.root) {
        project.queue.last_error = format!("Cannot persist capability refresh blocker: {error:#}");
    }
    if project.active_implementations.is_empty() {
        project.queue_lock = None;
    }
}
