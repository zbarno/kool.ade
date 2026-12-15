use super::*;
use crate::core::implementation::{
    CargoCacheSelection, Implementation, stage_selected_cargo_cache_for_test,
};
use crate::harness::{DependencyPreparationStatus, DependencyRequest};
use std::path::Path;

pub(super) fn implementation_state(
    repository: &Path,
    task_id: &str,
    project_id: &str,
) -> Implementation {
    serde_json::from_value(serde_json::json!({
        "ticket": "planning/tasks/cargo-staged-verification.md",
        "task_uid": task_id,
        "ticket_text": "Verify the synthetic crate offline",
        "branch": "fix/cargo-staged-verification-e2e",
        "base": "main",
        "base_commit": "synthetic-base",
        "task_repository": repository,
        "task_repository_kind": "clone",
        "status": "implementing",
        "detail": "Synthetic cache selection fixture",
        "pr_url": null,
        "verified_head": null,
        "workspace_uid": project_id
    }))
    .expect("synthetic Implementation state should include all required fields")
}

pub(super) fn restore_activity(
    repository: &Path,
    ticket: &str,
    task_id: &str,
    dependency_requests: Vec<DependencyRequest>,
) {
    crate::core::implementation::save_activity(
        repository,
        ticket,
        &LiveProgress {
            task_uid: Some(task_id.to_owned()),
            dependency_requests,
            ..Default::default()
        },
    )
    .unwrap();
}

pub(super) fn assert_rejected_activity_variants(
    repository: &Path,
    ticket: &str,
    task_id: &str,
    prepared: &DependencyRequest,
    session: &ExecutionSession,
    state: &Implementation,
    workspace: &WorkspaceRef,
) {
    let context = RejectionContext {
        repository,
        ticket,
        task_id,
        session,
        state,
        workspace,
    };
    let mut missing_preparation = prepared.clone();
    missing_preparation.preparation = None;
    assert_rejected(&context, missing_preparation, "no preparation evidence");

    let mut denied = prepared.clone();
    denied.decision = DependencyDecision::Reject;
    denied.status = DependencyRequestStatus::Denied;
    if let Some(preparation) = denied.preparation.as_mut() {
        preparation.status = Some(DependencyPreparationStatus::Denied);
    }
    assert_rejected(&context, denied, "lacks task-scoped user authorization");

    let mut invalid_references = prepared.clone();
    invalid_references
        .preparation
        .as_mut()
        .unwrap()
        .cache_refs
        .clear();
    assert_rejected(
        &context,
        invalid_references,
        "exactly one matching Cargo cache reference",
    );

    let mut missing_snapshot = prepared.clone();
    missing_snapshot.preparation.as_mut().unwrap().cache_refs[0].manifest_sha256 = "0".repeat(64);
    let error = persist_and_stage(&context, missing_snapshot).unwrap_err();
    assert_eq!(
        error
            .downcast_ref::<std::io::Error>()
            .map(std::io::Error::kind),
        Some(std::io::ErrorKind::NotFound),
        "expected missing cache snapshot to report NotFound, got {error:#}"
    );
}

struct RejectionContext<'a> {
    repository: &'a Path,
    ticket: &'a str,
    task_id: &'a str,
    session: &'a ExecutionSession,
    state: &'a Implementation,
    workspace: &'a WorkspaceRef,
}

fn assert_rejected(context: &RejectionContext<'_>, request: DependencyRequest, message: &str) {
    let error = persist_and_stage(context, request).unwrap_err();
    assert!(
        error.to_string().contains(message),
        "expected rejection containing {message:?}, got {error:#}"
    );
}

fn persist_and_stage(
    context: &RejectionContext<'_>,
    request: DependencyRequest,
) -> anyhow::Result<()> {
    crate::core::implementation::save_activity(
        context.repository,
        context.ticket,
        &LiveProgress {
            task_uid: Some(context.task_id.to_owned()),
            dependency_requests: vec![request],
            ..Default::default()
        },
    )
    .unwrap();
    stage_selected_cargo_cache_for_test(
        context.session,
        context.repository,
        context.state,
        context.repository,
        context.workspace,
        CargoCacheSelection {
            request_id: Some(&prepared_request_id(
                context.repository,
                context.ticket,
                context.task_id,
            )),
            task_id: Some(context.task_id),
            approved_manifest_sha256: None,
        },
    )
}

fn prepared_request_id(repository: &Path, ticket: &str, task_id: &str) -> String {
    crate::core::implementation::load_activity_for_task(repository, ticket, Some(task_id))
        .expect("negative activity should be persisted")
        .dependency_requests[0]
        .id
        .clone()
}
