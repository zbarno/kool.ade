use crate::{core::lifecycle::TaskRecord, runtime_qa::QaRunRequestV1};

#[derive(Clone, Copy)]
pub(super) enum SavedRequestIntent {
    Replay,
    New,
    SelectedTargetReplacement,
}

pub(super) fn preserve_empty_fixture_request(
    task: &TaskRecord,
    request: &mut QaRunRequestV1,
    intent: SavedRequestIntent,
) -> Result<(), String> {
    let Some(saved) = task
        .qa_execution
        .as_ref()
        .and_then(|execution| execution.request.as_ref())
    else {
        if matches!(intent, SavedRequestIntent::SelectedTargetReplacement) {
            return Err(
                "selected-target replacement requires a saved synthetic Desktop request".into(),
            );
        }
        return Ok(());
    };
    if saved.test_data_fixture_ref.as_deref()
        != Some(crate::runtime_qa::desktop_git_fixture::EMPTY_OFFLINE_REFERENCE)
    {
        if matches!(intent, SavedRequestIntent::SelectedTargetReplacement) {
            return Err(
                "selected-target replacement requires a saved synthetic Desktop request".into(),
            );
        }
        return Ok(());
    }

    if matches!(intent, SavedRequestIntent::SelectedTargetReplacement) {
        if saved.mode != crate::runtime_qa::QaRunMode::Production
            || saved.relevant_platforms != [crate::runtime_qa::QaPlatform::LinuxDesktop]
            || saved.workflow_subject.is_some()
            || saved.target_id.is_none()
            || request.test_data_fixture_ref.is_some()
            || request.relevant_platforms != [crate::runtime_qa::QaPlatform::LinuxDesktop]
            || request.workflow_subject.is_some()
            || request.target_id.is_none()
            || request.target_id == saved.target_id
            || request.qa_run_id == request.execution_session_id
            || request.qa_run_id == saved.qa_run_id
            || request.qa_run_id == saved.execution_session_id
            || request.execution_session_id == saved.qa_run_id
            || request.execution_session_id == saved.execution_session_id
        {
            return Err("selected-target replacement requires a fresh approved Linux Desktop target identity".into());
        }
        return request.validate();
    }

    if !matches!(
        request.test_data_fixture_ref.as_deref(),
        None | Some(crate::runtime_qa::desktop_git_fixture::EMPTY_OFFLINE_REFERENCE)
    ) || request.relevant_platforms != [crate::runtime_qa::QaPlatform::LinuxDesktop]
        || !same_except_synthetic_identity(saved, request)
    {
        return Err(
            "saved synthetic Desktop QA fixture request no longer matches the reviewed target"
                .into(),
        );
    }
    match intent {
        SavedRequestIntent::Replay => {
            request.qa_run_id.clone_from(&saved.qa_run_id);
            request
                .execution_session_id
                .clone_from(&saved.execution_session_id);
        }
        SavedRequestIntent::New => {
            if request.qa_run_id == saved.qa_run_id
                || request.qa_run_id == saved.execution_session_id
                || request.execution_session_id == saved.qa_run_id
                || request.execution_session_id == saved.execution_session_id
            {
                return Err(
                    "new synthetic Desktop QA request reused a saved run or session identity"
                        .into(),
                );
            }
        }
        SavedRequestIntent::SelectedTargetReplacement => unreachable!("handled above"),
    }
    request.test_data_fixture_ref = saved.test_data_fixture_ref.clone();
    request.validate()
}

fn same_except_synthetic_identity(saved: &QaRunRequestV1, target: &QaRunRequestV1) -> bool {
    let mut comparable = saved.clone();
    comparable.qa_run_id.clone_from(&target.qa_run_id);
    comparable
        .execution_session_id
        .clone_from(&target.execution_session_id);
    comparable.test_data_fixture_ref = None;
    let mut target = target.clone();
    target.test_data_fixture_ref = None;
    comparable == target
}

#[cfg(test)]
mod tests;
