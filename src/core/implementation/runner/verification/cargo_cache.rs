//! Reuse an explicitly selected, previously prepared Cargo snapshot for the
//! three repository quality commands. This path never prepares or downloads.

use crate::core::implementation::Implementation;
use crate::execution::contract::{DependencyCacheEcosystemV1, WorkspaceRef};
use crate::execution::session::ExecutionSession;
use crate::harness::{
    DependencyAuthorizationSource, DependencyDecision, DependencyKind, DependencyPreparationStatus,
    DependencyRequest, DependencyRequestStatus, PackageEcosystem,
};
use std::path::Path;

const REQUEST_ID_ENV: &str = "KOOLADE_RUST_VERIFICATION_CACHE_REQUEST_ID";
const TASK_ID_ENV: &str = "KOOLADE_RUST_VERIFICATION_CACHE_TASK_ID";

pub(super) fn is_reuse_command(command: &str) -> bool {
    matches!(
        command,
        "cargo +1.98.1 nextest run --locked --all-targets --no-fail-fast"
            | "cargo +1.98.1 test --locked --doc"
            | "cargo +1.98.1 clippy --locked --all-targets -- -D warnings"
    )
}

fn selected_request<'a>(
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

fn cache_reference_matches(
    reference: &crate::execution::contract::DependencyCacheRefV1,
    task_uid: &str,
    project_id: &str,
    target_arch: &str,
    lock_identity: &str,
) -> bool {
    reference.ecosystem == DependencyCacheEcosystemV1::Cargo
        && reference.task_id == task_uid
        && reference.project_id == project_id
        && reference.target_id == "local"
        && reference.target_arch == target_arch
        && reference.resolved_integrity == lock_identity
}

fn selection_matches_task(selected_task: Option<&str>, task_uid: &str) -> bool {
    selected_task == Some(task_uid)
}

fn selection_is_out_of_scope(selected_task: Option<&str>, task_uid: &str) -> bool {
    selected_task.is_some_and(|selected_task| selected_task != task_uid)
}

fn unicode_selection(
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

fn request_matches_identity(
    request: &DependencyRequest,
    task_uid: &str,
    lock_identity: &str,
) -> bool {
    request.task_id == task_uid
        && request.need.ecosystem == PackageEcosystem::Cargo
        && request.need.kind == DependencyKind::ExistingRestore
        && request.need.lockfile_identity.as_deref() == Some(lock_identity)
}

fn later_matching_denial_blocks(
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

pub(super) fn stage_selected(
    session: &ExecutionSession,
    repo: Option<&Path>,
    state: &Implementation,
    cwd: &Path,
    workspace: &WorkspaceRef,
) -> anyhow::Result<()> {
    let selection = unicode_selection(std::env::var_os(REQUEST_ID_ENV), "request ID")?;
    let selected_task = unicode_selection(std::env::var_os(TASK_ID_ENV), "task ID")?;
    stage_selected_with_selection(
        session,
        repo,
        state,
        cwd,
        workspace,
        selection.as_deref(),
        selected_task.as_deref(),
    )
}

pub(super) fn stage_selected_with_selection(
    session: &ExecutionSession,
    repo: Option<&Path>,
    state: &Implementation,
    cwd: &Path,
    workspace: &WorkspaceRef,
    selection: Option<&str>,
    selected_task: Option<&str>,
) -> anyhow::Result<()> {
    if let Some(task_id) = selected_task {
        crate::execution::contract::validate_identifier(task_id)
            .map_err(|_| anyhow::anyhow!("Selected Cargo cache task ID is malformed"))?;
    }
    if let Some(request_id) = selection {
        crate::execution::contract::validate_dependency_request_id(request_id)
            .map_err(|_| anyhow::anyhow!("Selected Cargo cache request ID is malformed"))?;
    }
    let Some(task_uid) = state.task_uid.as_deref() else {
        anyhow::ensure!(
            selection.is_none() && selected_task.is_none(),
            "Verification task identity is missing"
        );
        return Ok(());
    };
    if selection.is_none() && selected_task.is_none() {
        return Ok(());
    }
    anyhow::ensure!(
        selection.is_some() && selected_task.is_some(),
        "Selected Cargo cache task and request IDs must both be provided"
    );
    if selection_is_out_of_scope(selected_task, task_uid) {
        return Ok(());
    }
    anyhow::ensure!(
        selection_matches_task(selected_task, task_uid),
        "Selected Cargo cache task ID is missing"
    );
    anyhow::ensure!(
        selection.is_some_and(|value| !value.is_empty()),
        "Selected Cargo cache request ID is missing"
    );
    anyhow::ensure!(
        session.target_id() == "local",
        "Selected Cargo cache requires the local target"
    );
    let repo = repo.ok_or_else(|| {
        anyhow::anyhow!("Selected Cargo cache requires repository authorization evidence")
    })?;
    let activity = super::super::super::load_activity_for_task(repo, &state.ticket, Some(task_uid))
        .ok_or_else(|| anyhow::anyhow!("Current task dependency authorization is unavailable"))?;
    anyhow::ensure!(
        activity.task_uid.as_deref() == Some(task_uid),
        "Dependency authorization belongs to a different task"
    );
    let identity = crate::harness::resource_bridge::cargo_lockfile_identity(cwd)?;
    anyhow::ensure!(
        state.workspace_uid.as_deref() == Some(workspace.project_id.as_str())
            && workspace.task_id == task_uid,
        "Selected Cargo cache identity does not match the current task workspace"
    );
    let request = selected_request(&activity.dependency_requests, selection)?
        .expect("nonempty selection was checked");
    let request_index = activity
        .dependency_requests
        .iter()
        .position(|candidate| candidate.id == request.id)
        .expect("selected request is in the activity list");

    anyhow::ensure!(
        request_matches_identity(request, task_uid, &identity),
        "Selected request does not match this task and Cargo.lock"
    );
    anyhow::ensure!(
        !later_matching_denial_blocks(
            &activity.dependency_requests,
            request_index,
            task_uid,
            &identity,
        ),
        "A later matching dependency denial blocks selected Cargo cache reuse"
    );
    anyhow::ensure!(
        request.decision == DependencyDecision::UserAuthorizeForTask,
        "Selected cache request lacks task-scoped user authorization"
    );
    anyhow::ensure!(
        request.status == DependencyRequestStatus::Prepared,
        "Selected cache request was not prepared successfully"
    );
    let preparation = request
        .preparation
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("Selected request has no preparation evidence"))?;
    anyhow::ensure!(
        matches!(
            preparation.status,
            Some(
                DependencyPreparationStatus::Prepared
                    | DependencyPreparationStatus::AlreadyAvailable
            )
        ) && preparation.authorization_source == Some(DependencyAuthorizationSource::User),
        "Selected cache request preparation or authorization evidence is invalid"
    );
    let target_arch = session
        .cache_target_arch()
        .ok_or_else(|| anyhow::anyhow!("Cargo cache target architecture is unavailable"))?;
    let references: Vec<_> = preparation
        .cache_refs
        .iter()
        .filter(|reference| {
            cache_reference_matches(
                reference,
                task_uid,
                &workspace.project_id,
                &target_arch,
                &identity,
            )
        })
        .collect();
    anyhow::ensure!(
        references.len() == 1,
        "Selected request does not contain exactly one matching Cargo cache reference"
    );
    let reference = references[0];
    reference.validate()?;
    let store = crate::execution::DependencyCacheSnapshotStore::new(
        crate::persistence::state_root().join("runtime-qa-dependency-caches"),
    );
    let snapshot = store.get(&request.id, reference)?;
    session
        .stage_dependency_cache(snapshot)
        .map_err(super::result_failure::classify_execution_error)
}

#[cfg(test)]
mod tests;
