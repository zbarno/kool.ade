use crate::harness::{
    DependencyKind, DependencyRequest, DependencyRequestStatus, PackageEcosystem,
};

pub(super) fn selected_request<'a>(
    requests: &'a [DependencyRequest],
    selection: Option<&str>,
) -> anyhow::Result<Option<&'a DependencyRequest>> {
    let Some(selection) = selection.filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    let request = requests
        .iter()
        .filter(|request| request.id == selection)
        .collect::<Vec<_>>();
    anyhow::ensure!(
        request.len() <= 1,
        "Selected Cargo cache request ID is duplicated"
    );
    let request = request
        .into_iter()
        .next()
        .ok_or_else(|| anyhow::anyhow!("Selected Cargo cache request ID was not found"))?;
    Ok(Some(request))
}

pub(super) fn cache_reference_matches(
    reference: &crate::execution::contract::DependencyCacheRefV1,
    task_uid: &str,
    project_id: &str,
    target_arch: &str,
    lock_identity: &str,
) -> bool {
    reference.ecosystem == crate::execution::contract::DependencyCacheEcosystemV1::Cargo
        && reference.task_id == task_uid
        && reference.project_id == project_id
        && reference.target_id == "local"
        && reference.target_arch == target_arch
        && reference.resolved_integrity == lock_identity
}

pub(super) fn selection_matches_task(selected_task: Option<&str>, task_uid: &str) -> bool {
    selected_task == Some(task_uid)
}

pub(super) fn selection_is_out_of_scope(selected_task: Option<&str>, task_uid: &str) -> bool {
    selected_task.is_some_and(|selected_task| selected_task != task_uid)
}

pub(super) fn unicode_selection(
    value: Option<std::ffi::OsString>,
    name: &str,
) -> anyhow::Result<Option<String>> {
    value
        .map(|value| {
            value
                .into_string()
                .map_err(|_| anyhow::anyhow!("Selected Cargo cache {name} is not valid Unicode"))
        })
        .transpose()
}

pub(super) fn request_matches_identity(
    request: &DependencyRequest,
    task_uid: &str,
    lock_identity: &str,
) -> bool {
    request.task_id == task_uid
        && request.need.ecosystem == PackageEcosystem::Cargo
        && request.need.kind == DependencyKind::ExistingRestore
        && request.need.lockfile_identity.as_deref() == Some(lock_identity)
}

pub(super) fn later_matching_denial_blocks(
    requests: &[DependencyRequest],
    selected_index: usize,
    task_uid: &str,
    lock_identity: &str,
) -> bool {
    requests.iter().skip(selected_index + 1).any(|candidate| {
        candidate.task_id == task_uid
            && candidate.need.ecosystem == PackageEcosystem::Cargo
            && candidate.need.kind == DependencyKind::ExistingRestore
            && candidate.need.lockfile_identity.as_deref() == Some(lock_identity)
            && candidate.status == DependencyRequestStatus::Denied
    })
}
