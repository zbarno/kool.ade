//! Reuse an explicitly selected, previously prepared Cargo snapshot for
//! approved commands. This path never prepares or downloads.

use crate::core::implementation::Implementation;
use crate::execution::contract::WorkspaceRef;
use crate::execution::session::ExecutionSession;
use std::path::Path;

mod approval;
mod recovery;
mod report;
mod selection;
use approval::{
    automatic_restore_is_approved, manifest_matches_reference, valid_manifest_approval,
    validate_automatic_selection,
};
use recovery::recover_retained_user_snapshot;
#[cfg(test)]
use report::read_validated_cargo_lock;
use report::{read_validated_report_locks, validate_user_restore_authorization};
use selection::{
    cache_reference_matches, later_matching_denial_blocks, request_matches_identity,
    selected_request, selection_is_out_of_scope, selection_matches_task, unicode_selection,
};

const REQUEST_ID_ENV: &str = "KOOLADE_RUST_VERIFICATION_CACHE_REQUEST_ID";
const TASK_ID_ENV: &str = "KOOLADE_RUST_VERIFICATION_CACHE_TASK_ID";
const APPROVE_AUTOMATIC_MANIFEST_ENV: &str =
    "KOOLADE_RUST_VERIFICATION_APPROVE_AUTOMATIC_MANIFEST_SHA256";

#[derive(Clone, Copy, Debug)]
pub(crate) struct CargoCacheSelection<'a> {
    pub request_id: Option<&'a str>,
    pub task_id: Option<&'a str>,
    pub approved_manifest_sha256: Option<&'a str>,
}

pub(super) struct CargoCacheStage<'a> {
    pub session: &'a ExecutionSession,
    pub repo: Option<&'a Path>,
    pub state: &'a Implementation,
    pub cwd: &'a Path,
    pub workspace: &'a WorkspaceRef,
    pub command: &'a str,
    pub report_scratch: bool,
}

pub(super) fn is_reuse_command(command: &str) -> bool {
    matches!(
        command,
        "cargo +1.98.1 nextest run --locked --all-targets --no-fail-fast"
            | "cargo +1.98.1 nextest run --locked --offline --all-targets --no-fail-fast"
            | "cargo +1.98.1 test --locked --doc"
            | "cargo +1.98.1 test --locked --offline --doc"
            | "cargo +1.98.1 clippy --locked --all-targets -- -D warnings"
            | "cargo +1.98.1 clippy --locked --offline --all-targets -- -D warnings"
            | "cargo +1.98.1 clippy --locked --all-targets --offline -- -D warnings"
    )
}

pub(super) fn is_report_reuse_command(command: &str) -> bool {
    crate::execution::docker::sandbox::is_report_offline_rust_command(command)
}

pub(super) fn stage_selected(
    session: &ExecutionSession,
    repo: Option<&Path>,
    state: &Implementation,
    cwd: &Path,
    workspace: &WorkspaceRef,
    command: &str,
    report_scratch: bool,
) -> anyhow::Result<()> {
    let selection = unicode_selection(std::env::var_os(REQUEST_ID_ENV), "request ID")?;
    let selected_task = unicode_selection(std::env::var_os(TASK_ID_ENV), "task ID")?;
    let approved_manifest = unicode_selection(
        std::env::var_os(APPROVE_AUTOMATIC_MANIFEST_ENV),
        "manifest digest",
    )?;
    stage_selected_with_selection(
        CargoCacheStage {
            session,
            repo,
            state,
            cwd,
            workspace,
            command,
            report_scratch,
        },
        CargoCacheSelection {
            request_id: selection.as_deref(),
            task_id: selected_task.as_deref(),
            approved_manifest_sha256: approved_manifest.as_deref(),
        },
    )
}

pub(super) fn stage_selected_with_selection(
    input: CargoCacheStage<'_>,
    selectors: CargoCacheSelection<'_>,
) -> anyhow::Result<()> {
    let CargoCacheStage {
        session,
        repo,
        state,
        cwd,
        workspace,
        command,
        report_scratch,
    } = input;
    let CargoCacheSelection {
        request_id: selection,
        task_id: selected_task,
        approved_manifest_sha256: approved_manifest,
    } = selectors;
    if let Some(task_id) = selected_task {
        crate::execution::contract::validate_identifier(task_id)
            .map_err(|_| anyhow::anyhow!("Selected Cargo cache task ID is malformed"))?;
    }
    if let Some(request_id) = selection {
        crate::execution::contract::validate_dependency_request_id(request_id)
            .map_err(|_| anyhow::anyhow!("Selected Cargo cache request ID is malformed"))?;
    }
    if let Some(digest) = approved_manifest {
        anyhow::ensure!(
            valid_manifest_approval(digest),
            "Selected Cargo cache manifest approval must be 64 lowercase hexadecimal characters"
        );
    }
    validate_automatic_selection(selection, selected_task, approved_manifest)?;
    let Some(task_uid) = state.task_uid.as_deref() else {
        anyhow::ensure!(
            selection.is_none() && selected_task.is_none() && approved_manifest.is_none(),
            "Verification task identity is missing"
        );
        return Ok(());
    };
    if selection.is_none() && selected_task.is_none() && approved_manifest.is_none() {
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
    let identity = if report_scratch {
        anyhow::ensure!(
            is_report_reuse_command(command),
            "Report scratch cache command is outside the bounded offline Rust command set"
        );
        let scratch_lock = read_validated_report_locks(cwd, &state.task_repository)?;
        crate::harness::resource_bridge::cargo_lockfile_identity_from_contents(
            std::str::from_utf8(&scratch_lock.bytes)?,
        )?
    } else {
        anyhow::ensure!(
            is_reuse_command(command),
            "Application cache reuse command is outside the existing gate allowlist"
        );
        crate::harness::resource_bridge::cargo_lockfile_identity(cwd)?
    };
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
    if approved_manifest.is_some() {
        anyhow::ensure!(
            automatic_restore_is_approved(request),
            "Selected cache request lacks valid automatic restore evidence"
        );
    } else {
        validate_user_restore_authorization(request)?;
    }
    let target_arch = session
        .cache_target_arch()
        .ok_or_else(|| anyhow::anyhow!("Cargo cache target architecture is unavailable"))?;
    let preparation = request
        .preparation
        .as_ref()
        .expect("preparation was validated");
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
    if let Some(approved_manifest) = approved_manifest {
        anyhow::ensure!(
            manifest_matches_reference(reference, approved_manifest),
            "Selected Cargo cache manifest does not match the approved digest"
        );
    }
    reference.validate()?;
    let store = crate::execution::DependencyCacheSnapshotStore::new(
        crate::persistence::state_root().join("runtime-qa-dependency-caches"),
    );
    let snapshot = match store.get(&request.id, reference) {
        Ok(snapshot) => snapshot,
        Err(error)
            if error
                .downcast_ref::<crate::execution::MissingDependencyCacheSnapshotDirectory>()
                .is_some() =>
        {
            if approved_manifest.is_some() {
                return Err(error.context("Selected Cargo cache snapshot is no longer retained"));
            }
            let Some(snapshot) = recover_retained_user_snapshot(
                &store,
                &activity.dependency_requests,
                request_index,
                task_uid,
                &identity,
                reference,
            )?
            else {
                return Err(error.context(
                    "Selected Cargo cache snapshot is no longer retained; no fully authorized matching snapshot is available",
                ));
            };
            snapshot
        }
        Err(error) => return Err(error),
    };
    session
        .stage_dependency_cache(snapshot)
        .map_err(super::result_failure::classify_execution_error)
}

#[cfg(test)]
mod tests;
