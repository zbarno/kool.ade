use super::super::{Project, event_uid, recipe_queue, request};
use crate::{
    core::lifecycle::{LifecycleStore, QaExecutionStatusV1, TaskRecord},
    project_runtime::{AppSurface, ProjectRuntimeStore},
    runtime_qa::{QaRunRequestV1, desktop_git_fixture},
};

/// An explicit fixture target selection replaces only an undispatched request.
/// Leave the old run and its approvals intact until the new receipts exist.
pub(super) fn refresh_pending(
    project: &mut Project,
    task: &TaskRecord,
    previous: &QaRunRequestV1,
    notices: &mut Vec<String>,
) -> bool {
    if !task.qa_execution.as_ref().is_some_and(|execution| {
        execution.status == QaExecutionStatusV1::Pending
            && execution.dispatch_task_revision.is_none()
            && execution.request.as_ref() == Some(previous)
    }) {
        return false;
    }
    let runtime = ProjectRuntimeStore::new(&project.state.planning_store);
    let Ok(Some(manifest)) = runtime.load_manifest() else {
        return false;
    };
    let Some(selected) = manifest.selected_target_id.as_deref() else {
        return false;
    };
    if previous.target_id.as_deref() == Some(selected)
        || !manifest.candidate_targets.iter().any(|target| {
            target.target_id == selected
                && Some(target.owning_task_id.as_str()) == task.planning_item_uid.as_deref()
                && target.app_surface == AppSurface::LinuxDesktop
                && desktop_git_fixture::bundle_path(target.fixture_ref.as_deref())
                    .is_ok_and(|fixture| fixture.is_some())
        })
    {
        return false;
    }

    match recipe_queue::start_for_selected_target(project, task, selected) {
        Ok(Some(worker)) => {
            project.activity.runtime_recipe_worker = Some(worker);
            notices.push(
                "An approved runtime recipe started for the selected Git fixture target.".into(),
            );
            return true;
        }
        Ok(None) => {}
        Err(reason) => {
            notices.push(format!(
                "Runtime QA cannot start a recipe for the selected Git fixture target: {reason}"
            ));
            return true;
        }
    }

    let notice = match request::prepare_new_request(project, task) {
        Ok(prepared)
            if prepared.request.target_id.as_deref() == Some(selected)
                && preserves_review(previous, &prepared.request) =>
        {
            let id = event_uid(
                &task.task_uid,
                task.revision,
                "runtime-qa-fixture-target-v1",
            );
            match LifecycleStore::new(&project.state.planning_store).queue_runtime_qa(
                &task.task_uid,
                task.revision,
                &id,
                prepared.request,
            ) {
                Ok(_) => {
                    "Runtime QA is ready for new scenarios against the selected Git fixture target."
                        .into()
                }
                Err(error) => {
                    format!("Runtime QA could not refresh its selected Git fixture target: {error}")
                }
            }
        }
        Ok(_) => {
            "The selected Git fixture target could not retain the reviewed task and source binding."
                .into()
        }
        Err(reason) => {
            format!("Runtime QA is waiting for the selected Git fixture target: {reason}")
        }
    };
    notices.push(notice);
    true
}

fn preserves_review(previous: &QaRunRequestV1, replacement: &QaRunRequestV1) -> bool {
    replacement
        .desktop_git_bundle_path()
        .is_ok_and(|fixture| fixture.is_some())
        && replacement.target_id != previous.target_id
        && replacement.qa_run_id != previous.qa_run_id
        && replacement.execution_session_id != previous.execution_session_id
        && replacement.parent_task_uid == previous.parent_task_uid
        && replacement.planning_item_uid == previous.planning_item_uid
        && replacement.feature_uid == previous.feature_uid
        && replacement.code_head_sha == previous.code_head_sha
        && replacement.complete_diff_hash == previous.complete_diff_hash
        && replacement.review_subject_sha256 == previous.review_subject_sha256
        && replacement.approved_spec_hash == previous.approved_spec_hash
        && replacement.requirement_ids == previous.requirement_ids
        && replacement.acceptance_criteria == previous.acceptance_criteria
        && replacement.author_run_id == previous.author_run_id
        && replacement.author_session_id == previous.author_session_id
}

#[cfg(test)]
mod tests;
