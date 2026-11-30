use super::super::{Project, event_uid, request};
use crate::{
    artifacts::planning_store::StoreError,
    core::lifecycle::{LifecycleStore, QaExecutionStatusV1, TaskRecord},
    execution::docker::images::ImageLock,
    runtime_qa::{QaRunMode, QaRunRequestV1},
};

static RELEASE_LOCK: std::sync::OnceLock<Option<ImageLock>> = std::sync::OnceLock::new();

/// Recover a queued request after release of its exact pinned image. Existing
/// approvals stay with the old run. The new request must wait for its own.
pub(super) fn refresh_pending_request(
    project: &Project,
    task: &TaskRecord,
    previous: &QaRunRequestV1,
    notices: &mut Vec<String>,
) -> bool {
    if !pending_experimental(task, previous)
        || !RELEASE_LOCK
            .get_or_init(|| ImageLock::bundled().ok())
            .as_ref()
            .is_some_and(|lock| production_image_matches(lock, previous))
    {
        return false;
    }
    let Ok(prepared) = request::prepare_at_revision(project, task, task.revision) else {
        return false;
    };
    let lifecycle = LifecycleStore::new(&project.state.planning_store);
    match queue_replacement(&lifecycle, task, previous, prepared.request) {
        Ok(false) => false,
        Ok(true) => {
            notices.push(format!(
                "Runtime QA for task {} has switched to its released image policy. Generate and approve scenarios for the fresh production request.",
                task.planning_item_uid.as_deref().unwrap_or(&task.task_uid)
            ));
            true
        }
        Err(error) => {
            notices.push(format!(
                "Runtime QA could not replace the pending experimental request: {error}"
            ));
            true
        }
    }
}

fn pending_experimental(task: &TaskRecord, request: &QaRunRequestV1) -> bool {
    request.mode == QaRunMode::Experimental
        && task.qa_execution.as_ref().is_some_and(|execution| {
            execution.status == QaExecutionStatusV1::Pending
                && execution.dispatch_task_revision.is_none()
                && execution.request.as_ref() == Some(request)
        })
}

fn production_image_matches(lock: &ImageLock, request: &QaRunRequestV1) -> bool {
    let (Some(profile), Some(digest)) =
        (request.runtime_image_profile, &request.runtime_image_digest)
    else {
        return false;
    };
    lock.select(profile, "amd64")
        .is_ok_and(|image| image.digest == *digest)
}

fn queue_replacement(
    lifecycle: &LifecycleStore<'_>,
    task: &TaskRecord,
    previous: &QaRunRequestV1,
    replacement: QaRunRequestV1,
) -> Result<bool, StoreError> {
    if !pending_experimental(task, previous) || !same_reviewed_inputs(previous, &replacement) {
        return Ok(false);
    }
    let id = event_uid(
        &task.task_uid,
        task.revision,
        "runtime-qa-release-request-v1",
    );
    lifecycle.queue_runtime_qa(&task.task_uid, task.revision, &id, replacement)?;
    Ok(true)
}

fn same_reviewed_inputs(previous: &QaRunRequestV1, replacement: &QaRunRequestV1) -> bool {
    if replacement.mode != QaRunMode::Production
        || previous.qa_run_id == replacement.qa_run_id
        || previous.execution_session_id == replacement.execution_session_id
    {
        return false;
    }
    let mut comparable = replacement.clone();
    comparable.mode = previous.mode;
    comparable.qa_run_id.clone_from(&previous.qa_run_id);
    comparable
        .execution_session_id
        .clone_from(&previous.execution_session_id);
    comparable == *previous
}

#[cfg(test)]
mod tests;
