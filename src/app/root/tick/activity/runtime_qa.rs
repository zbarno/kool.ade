use crate::{app::session::Project, core::lifecycle::LifecycleStore};
pub(in crate::app::root) use prerequisites::event_uid;
use prerequisites::unavailable_reason;

pub(super) mod advance;
pub(in crate::app::root) mod scenario_status;
pub(super) use advance::computer_use_context::ComputerQaRuntimeContextV1;
mod incomplete_revision;
mod prerequisites;
pub(crate) mod recipe_queue;
mod recovery_guard;
mod reports;
mod request;
#[cfg(test)]
#[path = "runtime_qa/test_support.rs"]
pub(crate) mod test_support;
mod worker;
#[cfg(target_os = "linux")]
pub(in crate::app::root) mod workflow_applicability;
#[cfg(target_os = "linux")]
pub(crate) mod workflow_dispatch;

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn execute_rootless_runtime_qa_review(
    harness: &dyn crate::harness::AiHarness,
    request: &crate::runtime_qa::QaRunRequestV1,
    scenarios: &[crate::runtime_qa::QaScenarioV1],
    evidence: &crate::runtime_qa::QaEvidenceManifestV1,
    candidate: &crate::runtime_qa::QaResultV1,
    screenshots: &[crate::runtime_qa::QaScreenshotArtifactV1],
    workspace: &crate::execution::contract::WorkspaceRef,
    task_clone: &std::path::Path,
    reviewer_run: &str,
    reviewer_session: &str,
    cancelled: std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> Result<crate::harness::prompt_catalog::ReviewVerdictV1, String> {
    worker::execute_review_for_rootless_test(
        harness,
        request,
        scenarios,
        evidence,
        candidate,
        screenshots,
        workspace,
        task_clone,
        reviewer_run,
        reviewer_session,
        cancelled,
    )
}

#[cfg(test)]
pub(crate) use worker::{
    RootlessDesktopDispatch, RootlessTaskQaDispatch, prepare_rootless_desktop_dispatch,
    prepare_rootless_task_qa_dispatch,
};

/// Reconciles durable QA requests on every project tick. Missing trusted
/// runtime assets become persisted blockers; this path never invents test
/// commands, reviewer provenance, or a passing result.
pub(super) use advance::advance_runtime_qa;

pub(crate) fn request_scenario_revision(
    project: &Project,
    previous: &crate::runtime_qa::QaRunRequestV1,
    revision: u64,
    digest: &str,
    feedback: String,
) -> Result<(), String> {
    let lifecycle = LifecycleStore::new(&project.state.planning_store);
    let task = lifecycle
        .load_task(&previous.parent_task_uid)
        .map_err(|e| e.to_string())?;
    let request = request::prepare_new_request(project, &task)?.request;
    let event = crate::core::lifecycle::TaskEvent::RuntimeQaScenarioRevisionRequested {
        request: Box::new(request),
        previous_proposal_sha256: digest.to_owned(),
        feedback,
    };
    lifecycle
        .apply_task_event(
            &task.task_uid,
            revision,
            &event_uid(&task.task_uid, revision, "revise-runtime-qa-scenarios"),
            event,
        )
        .map(|_| ())
        .map_err(|e| e.to_string())
}

pub(crate) use incomplete_revision::{
    revision_window_is_current, validated_incomplete_report_context,
};
pub(crate) use recovery_guard::acquire_reportless_run_lock;

pub(crate) fn validate_request_fresh(
    project: &Project,
    task_uid: &str,
    expected: &crate::runtime_qa::QaRunRequestV1,
) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    if expected.workflow_subject.is_some() {
        if task_uid != expected.parent_task_uid {
            return Err("Runtime QA request belongs to another task".into());
        }
        return request::workflow::current::prepare(project, expected)
            .map(|_| ())
            .map_err(|e| e.to_string());
    }
    let lifecycle = LifecycleStore::new(&project.state.planning_store);
    let task = lifecycle
        .load_task(task_uid)
        .map_err(|error| error.to_string())?;
    let prepared = request::prepare(project, &task)?;
    if prepared.request != *expected {
        return Err("Runtime QA request inputs changed; generate a fresh proposal for the current reviewed build.".into());
    }
    Ok(())
}

pub(crate) fn scenario_source_evidence(
    project: &Project,
    task: &crate::core::lifecycle::TaskRecord,
    expected: &crate::runtime_qa::QaRunRequestV1,
) -> Result<crate::runtime_qa::scenario_synthesis::QaScenarioSourceEvidenceV1, String> {
    let prepared = request::prepare(project, task)?;
    if prepared.request != *expected {
        return Err("Runtime QA request changed while source evidence was collected.".into());
    }
    request::scenario_synthesis_evidence(project, task, &prepared)
}

pub(crate) fn persist_synthesized_proposal(
    project: &Project,
    request_snapshot: &crate::runtime_qa::QaRunRequestV1,
    proposal: &crate::runtime_qa::QaScenarioProposalV1,
) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    if request_snapshot.workflow_subject.is_some() {
        let (prepared, revision) = request::workflow::current::prepare(project, request_snapshot)
            .map_err(|e| e.to_string())?;
        let evidence = request::source_evidence(project, &prepared)?;
        let store = crate::runtime_qa::RuntimeQaStore::new(
            crate::runtime_qa::RuntimeQaStore::local_root_for_workspace(
                project.state.planning_store.project_id,
            )?,
        );
        return crate::runtime_qa::scenario_synthesis::persist_proposal_if_fresh(
            &store,
            request_snapshot,
            proposal,
            &evidence,
            &prepared.request,
            revision,
        );
    }
    let lifecycle = LifecycleStore::new(&project.state.planning_store);
    let task = lifecycle
        .load_task(&request_snapshot.parent_task_uid)
        .map_err(|error| error.to_string())?;
    let current = request::prepare(project, &task)?.request;
    let evidence = scenario_source_evidence(project, &task, request_snapshot)?;
    let store = crate::runtime_qa::RuntimeQaStore::new(
        crate::runtime_qa::RuntimeQaStore::local_root_for_workspace(
            project.state.planning_store.project_id,
        )
        .map_err(|error| format!("local runtime QA evidence storage is unavailable: {error}"))?,
    );
    crate::runtime_qa::scenario_synthesis::persist_proposal_if_fresh(
        &store,
        request_snapshot,
        proposal,
        &evidence,
        &current,
        task.revision,
    )
}

#[cfg(target_os = "linux")]
pub(in crate::app::root) fn workflow_scenario_inputs(
    project: &Project,
    task: uuid::Uuid,
    run: &str,
) -> Result<
    (
        crate::runtime_qa::QaRunRequestV1,
        u64,
        crate::runtime_qa::scenario_synthesis::QaScenarioSourceEvidenceV1,
        std::path::PathBuf,
    ),
    String,
> {
    let (_, _, request) =
        request::workflow::current::recorded(project, task).map_err(|e| e.to_string())?;
    if request.qa_run_id != run {
        return Err("Runtime QA request has been superseded".into());
    }
    let (prepared, revision) =
        request::workflow::current::prepare(project, &request).map_err(|e| e.to_string())?;
    Ok((
        request,
        revision,
        request::source_evidence(project, &prepared)?,
        prepared.task_clone,
    ))
}

#[cfg(target_os = "linux")]
pub(in crate::app::root) fn recorded_workflow_request(
    project: &Project,
    task: uuid::Uuid,
    execution: uuid::Uuid,
) -> anyhow::Result<crate::runtime_qa::QaRunRequestV1> {
    let (_, current, request) = request::workflow::current::recorded(project, task)?;
    anyhow::ensure!(current == execution, "workflow execution changed");
    Ok(request)
}
