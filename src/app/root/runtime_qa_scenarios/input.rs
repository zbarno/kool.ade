use crate::core::lifecycle::{LifecycleStore, TaskPhase};
pub(super) fn request_for_ticket(
    project: &crate::app::session::Project,
    ticket: &str,
) -> Result<
    (
        crate::runtime_qa::QaRunRequestV1,
        u64,
        crate::runtime_qa::scenario_synthesis::QaScenarioSourceEvidenceV1,
        String,
        std::path::PathBuf,
        std::path::PathBuf,
    ),
    String,
> {
    #[cfg(target_os = "linux")]
    if let Some(id) = ticket.strip_prefix("workflow-run/") {
        let (task, run) = id.split_once('/').ok_or("invalid workflow QA reference")?;
        let task = uuid::Uuid::parse_str(task).map_err(|e| e.to_string())?;
        let (request, revision, evidence, checkout) =
            crate::app::root::tick::activity::runtime_qa::workflow_scenario_inputs(
                project, task, run,
            )?;
        let project_id = project.state.planning_store.project_id;
        return Ok((
            request,
            revision,
            evidence,
            project_id.to_string(),
            checkout,
            crate::runtime_qa::RuntimeQaStore::local_root_for_workspace(project_id)?,
        ));
    }
    let document = project
        .task_documents
        .iter()
        .find(|document| document.path == ticket)
        .ok_or_else(|| "Task details no longer identify a saved task.".to_owned())?;
    let item_uid = document
        .identity
        .as_ref()
        .map(|identity| identity.uid.as_str())
        .ok_or_else(|| "Task has no stable planning identity.".to_owned())?;
    let lifecycle = LifecycleStore::new(&project.state.planning_store);
    let task = lifecycle
        .task_for_planning_item(item_uid)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "Task lifecycle record is unavailable.".to_owned())?;
    if task.phase != TaskPhase::AwaitingRuntimeQa {
        return Err(
            "Runtime QA scenarios can only be generated for a task awaiting runtime QA.".into(),
        );
    }
    let request = task
        .qa_execution
        .as_ref()
        .and_then(|state| state.request.clone())
        .ok_or_else(|| "The immutable reviewed build request is not ready.".to_owned())?;
    request.require_runnable()?;
    request.validate()?;
    let source_evidence = crate::app::root::tick::activity::runtime_qa::scenario_source_evidence(
        project, &task, &request,
    )?;
    let store_root = crate::runtime_qa::RuntimeQaStore::local_root_for_workspace(
        project.state.planning_store.project_id,
    )?;
    Ok((
        request,
        task.revision,
        source_evidence,
        project
            .state
            .planning_store
            .project_id
            .hyphenated()
            .to_string(),
        project.state.repo_root.clone(),
        store_root,
    ))
}
