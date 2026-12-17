use super::{
    cache_reference_matches, request_matches_identity, validate_user_restore_authorization,
};
use crate::{
    execution::{
        DependencyCacheSnapshotStore, MissingDependencyCacheSnapshotDirectory,
        contract::DependencyCacheRefV1,
    },
    harness::{DependencyRequest, resource_bridge::CacheSnapshot},
};
use std::collections::HashMap;

pub(super) fn recover_retained_user_snapshot(
    store: &DependencyCacheSnapshotStore,
    requests: &[DependencyRequest],
    selected_index: usize,
    task_uid: &str,
    identity: &str,
    reference: &DependencyCacheRefV1,
) -> anyhow::Result<Option<CacheSnapshot>> {
    let mut request_id_counts = HashMap::new();
    for request in requests {
        *request_id_counts
            .entry(request.id.as_str())
            .or_insert(0usize) += 1;
    }
    let later_requests = requests.iter().skip(selected_index.saturating_add(1));
    if later_requests.clone().any(|candidate| {
        candidate.task_id == task_uid
            && candidate.need.ecosystem == crate::harness::PackageEcosystem::Cargo
            && candidate.need.kind == crate::harness::DependencyKind::ExistingRestore
            && candidate.need.lockfile_identity.as_deref() == Some(identity)
            && candidate.status == crate::harness::DependencyRequestStatus::Denied
    }) {
        return Ok(None);
    }

    let mut retained_snapshot = None;
    for candidate in later_requests {
        if !request_matches_identity(candidate, task_uid, identity)
            || validate_user_restore_authorization(candidate).is_err()
        {
            continue;
        }
        let Some(preparation) = candidate.preparation.as_ref() else {
            continue;
        };
        let scoped_refs: Vec<_> = preparation
            .cache_refs
            .iter()
            .filter(|candidate_ref| {
                cache_reference_matches(
                    candidate_ref,
                    task_uid,
                    &reference.project_id,
                    &reference.target_arch,
                    identity,
                )
            })
            .collect();
        if !scoped_refs.contains(&reference) {
            continue;
        }
        let has_duplicate_ref = scoped_refs.len() != 1;
        anyhow::ensure!(
            crate::execution::contract::validate_dependency_request_id(&candidate.id).is_ok(),
            "Matching Cargo cache request ID is malformed"
        );
        let snapshot = match store.get(&candidate.id, reference) {
            Ok(snapshot) => snapshot,
            Err(error)
                if error
                    .downcast_ref::<MissingDependencyCacheSnapshotDirectory>()
                    .is_some() =>
            {
                continue;
            }
            Err(_) => anyhow::bail!("Matching retained Cargo cache snapshot is invalid"),
        };
        anyhow::ensure!(
            !has_duplicate_ref,
            "Matching retained Cargo cache request contains ambiguous scoped references"
        );
        anyhow::ensure!(
            request_id_counts.get(candidate.id.as_str()) == Some(&1),
            "Matching retained Cargo cache request ID is duplicated"
        );
        anyhow::ensure!(
            retained_snapshot.is_none(),
            "Multiple retained authorized Cargo cache requests match this snapshot"
        );
        retained_snapshot = Some(snapshot);
    }
    Ok(retained_snapshot)
}

#[cfg(all(test, unix))]
mod tests;
