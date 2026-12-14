use super::super::{Project, event_uid, recipe_queue, request};
use crate::{
    core::lifecycle::{LifecycleStore, QaExecutionStatusV1, TaskRecord},
    project_runtime::{AppSurface, ProjectRuntimeStore},
    runtime_qa::{QaPlatform, QaRunMode, QaRunRequestV1, RuntimeQaStore, desktop_git_fixture},
};

/// An explicit fixture target selection replaces only an undispatched request.
/// Leave the old run and its approvals intact until the new receipts exist.
/// The synthetic-fixture exception is limited to a fresh, locally approved,
/// no-fixture Linux Desktop target with no scenario approval on the old run.
pub(super) fn refresh_pending(
    project: &mut Project,
    task: &TaskRecord,
    previous: &QaRunRequestV1,
    notices: &mut Vec<String>,
) -> bool {
    if !pending_undispatched_request(task, previous) {
        return false;
    }
    let runtime = ProjectRuntimeStore::new(&project.state.planning_store);
    let Ok(Some(manifest)) = runtime.load_manifest() else {
        return false;
    };
    let Some(selected) = manifest.selected_target_id.as_deref() else {
        return false;
    };
    if previous.target_id.as_deref() == Some(selected) {
        return false;
    }
    let Some(target) = manifest.candidate_targets.iter().find(|target| {
        target.target_id == selected
            && Some(target.owning_task_id.as_str()) == task.planning_item_uid.as_deref()
            && target.app_surface == AppSurface::LinuxDesktop
    }) else {
        return false;
    };
    let bundle_target = desktop_git_fixture::bundle_path(target.fixture_ref.as_deref())
        .is_ok_and(|fixture| fixture.is_some());
    let empty_fixture_replacement = is_empty_fixture_replacement(previous, target);
    if !bundle_target && !empty_fixture_replacement {
        return false;
    }
    if empty_fixture_replacement
        && (!target.target_id.starts_with("user-target-")
            || runtime
                .verify_user_target_approval(&manifest, target)
                .is_err()
            || !has_no_scenario_approval(project, previous))
    {
        return false;
    }

    match recipe_queue::start_for_selected_target(project, task, selected) {
        Ok(Some(worker)) => {
            project.activity.runtime_recipe_worker = Some(worker);
            notices.push(
                "An approved runtime recipe started for the selected Linux Desktop target.".into(),
            );
            return true;
        }
        Ok(None) => {}
        Err(reason) => {
            notices.push(format!(
                "Runtime QA cannot start a recipe for the selected Linux Desktop target: {reason}"
            ));
            return true;
        }
    }

    let prepared_request = if empty_fixture_replacement {
        request::prepare_selected_target_replacement(project, task)
    } else {
        request::prepare_new_request(project, task)
    };
    let notice = match prepared_request {
        Ok(prepared)
            if prepared.request.target_id.as_deref() == Some(selected)
                && preserves_review(previous, &prepared.request)
                && (!empty_fixture_replacement
                    || (prepared.request.test_data_fixture_ref.is_none()
                        && has_no_scenario_approval(project, previous))) =>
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
                    "Runtime QA is ready for new scenarios against the selected Linux Desktop target."
                        .into()
                }
                Err(error) => {
                    format!("Runtime QA could not refresh its selected Git fixture target: {error}")
                }
            }
        }
        Ok(_) => {
            "The selected Linux Desktop target could not retain the reviewed task and source binding."
                .into()
        }
        Err(reason) => {
            format!("Runtime QA is waiting for the selected Linux Desktop target: {reason}")
        }
    };
    notices.push(notice);
    true
}

fn preserves_review(previous: &QaRunRequestV1, replacement: &QaRunRequestV1) -> bool {
    let has_approved_fixture = replacement
        .desktop_git_bundle_path()
        .is_ok_and(|fixture| fixture.is_some());
    (has_approved_fixture || replacement.test_data_fixture_ref.is_none())
        && replacement.target_id != previous.target_id
        && replacement.qa_run_id != previous.qa_run_id
        && replacement.execution_session_id != previous.execution_session_id
        && replacement.mode == previous.mode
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
        && replacement.workflow_subject == previous.workflow_subject
}

fn is_empty_fixture_replacement(
    previous: &QaRunRequestV1,
    target: &crate::project_runtime::AppTargetV1,
) -> bool {
    previous.mode == QaRunMode::Production
        && previous.relevant_platforms == [QaPlatform::LinuxDesktop]
        && previous.test_data_fixture_ref.as_deref()
            == Some(desktop_git_fixture::EMPTY_OFFLINE_REFERENCE)
        && previous.workflow_subject.is_none()
        && target.app_surface == AppSurface::LinuxDesktop
        && previous.target_id.as_deref() != Some(target.target_id.as_str())
        && target.fixture_ref.is_none()
}

fn pending_undispatched_request(task: &TaskRecord, previous: &QaRunRequestV1) -> bool {
    task.qa_execution.as_ref().is_some_and(|execution| {
        execution.status == QaExecutionStatusV1::Pending
            && execution.dispatch_task_revision.is_none()
            && execution.request.as_ref() == Some(previous)
    })
}

fn has_no_scenario_approval(project: &Project, request: &QaRunRequestV1) -> bool {
    RuntimeQaStore::local_root_for_workspace(project.state.planning_store.project_id)
        .and_then(|root| RuntimeQaStore::new(root).approved_scenarios_exist(request))
        .is_ok_and(|exists| !exists)
}

#[cfg(test)]
mod tests;
