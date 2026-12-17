use crate::harness::{DependencyRequest, LiveProgress};

pub(in super::super) fn latest_request_with_cache_ref(
    updates: &std::sync::mpsc::Receiver<LiveProgress>,
    request_id: &str,
    cache_ref: &crate::execution::contract::DependencyCacheRefV1,
) -> DependencyRequest {
    updates
        .try_iter()
        .filter_map(|update| {
            update.dependency_requests.into_iter().find(|request| {
                request.id == request_id
                    && request
                        .preparation
                        .as_ref()
                        .is_some_and(|preparation| preparation.cache_refs.contains(cache_ref))
            })
        })
        .last()
        .expect("broker activity should record the retained cache reference")
}
