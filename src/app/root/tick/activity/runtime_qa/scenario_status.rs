use crate::app::{
    manager::{RuntimeQaScenarioStatus, WorkspaceActivity},
    session::Project,
};

pub(super) fn finish_completed_synthesis(project: &mut Project) {
    let result = project
        .activity
        .runtime_qa_scenario_synthesis
        .as_ref()
        .and_then(|worker| worker.take_result());
    let Some(result) = result else { return };
    let identity = project
        .activity
        .runtime_qa_scenario_synthesis
        .as_ref()
        .map(|worker| (worker.task_uid.clone(), worker.run_uid.clone()));
    project.activity.runtime_qa_scenario_synthesis = None;
    let Some((task_uid, run_uid)) = identity else {
        return;
    };
    match result {
        Ok((request, proposal)) => {
            project
                .activity
                .runtime_qa_scenario_status
                .remove(&task_uid);
            if let Err(error) = super::persist_synthesized_proposal(project, &request, &proposal) {
                record(
                    &mut project.activity,
                    task_uid,
                    run_uid,
                    failure_kind(&error),
                );
            } else {
                project.activity.pending.push(
                    "Runtime QA scenario proposal was saved. Review the exact scenarios in Task Details and approve them before execution.".into(),
                );
            }
        }
        Err(error) => record(
            &mut project.activity,
            task_uid,
            run_uid,
            failure_kind(&error),
        ),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum StatusKind {
    SchemaRejected,
    ProviderFailure,
    SaveFailure,
    InvalidProposal,
    StaleRequest,
    Cancelled,
    EmptyScenarios,
    TooManyScenarios,
}

pub(super) fn failure_kind(error: &str) -> StatusKind {
    let normalized = error.to_ascii_lowercase();
    if normalized.contains("cancel") {
        StatusKind::Cancelled
    } else if normalized.contains("changed") || normalized.contains("stale") {
        StatusKind::StaleRequest
    } else if normalized.contains("provider failure") {
        StatusKind::ProviderFailure
    } else if normalized.contains("schema rejection") {
        StatusKind::SchemaRejected
    } else if normalized.contains("no scenarios") {
        StatusKind::EmptyScenarios
    } else if normalized.contains("scenario count exceeds") {
        StatusKind::TooManyScenarios
    } else if normalized.contains("save") || normalized.contains("persist") {
        StatusKind::SaveFailure
    } else {
        StatusKind::InvalidProposal
    }
}

pub(super) fn record(
    activity: &mut WorkspaceActivity,
    task_uid: String,
    run_uid: String,
    kind: StatusKind,
) {
    let message = match kind {
        StatusKind::SchemaRejected => {
            "The scenario provider response did not match the required schema. Review the approved criteria and finished build evidence, then start a fresh synthesis."
        }
        StatusKind::ProviderFailure => {
            "The scenario provider could not complete synthesis. Check the provider and retry when it is available."
        }
        StatusKind::SaveFailure => {
            "The scenario proposal could not be saved. Refresh Task Details and generate a fresh proposal."
        }
        StatusKind::InvalidProposal => {
            "Scenario generation did not produce a valid proposal. Review the approved criteria and finished build evidence, then start a fresh synthesis."
        }
        StatusKind::StaleRequest => {
            "The scenario result was discarded because this task or QA request changed. Open the current QA request and generate scenarios again."
        }
        StatusKind::Cancelled => {
            "Scenario generation was cancelled. Start a fresh synthesis when ready."
        }
        StatusKind::EmptyScenarios => {
            "The scenario model returned an empty list. Check that approved criteria are present, add observed controls or coordinates if useful, then explicitly generate a fresh proposal."
        }
        StatusKind::TooManyScenarios => {
            "The scenario model returned more scenarios than this QA request allows. Reduce the scope through the approved criteria, then explicitly generate a fresh proposal."
        }
    };
    let statuses = &mut activity.runtime_qa_scenario_status;
    statuses.remove(&task_uid);
    while statuses.len() >= 32 {
        let Some(oldest) = statuses.keys().next().cloned() else {
            break;
        };
        statuses.remove(&oldest);
    }
    statuses.insert(task_uid, RuntimeQaScenarioStatus { run_uid, message });
}

pub(in crate::app::root) fn for_request(
    project: &Project,
    request: &crate::runtime_qa::QaRunRequestV1,
) -> Option<String> {
    status_for_request(
        &project.activity.runtime_qa_scenario_status,
        &request.parent_task_uid,
        &request.qa_run_id,
    )
    .map(str::to_owned)
}

fn status_for_request(
    statuses: &std::collections::BTreeMap<String, RuntimeQaScenarioStatus>,
    task_uid: &str,
    run_uid: &str,
) -> Option<&'static str> {
    statuses
        .get(task_uid)
        .filter(|status| status.run_uid == run_uid)
        .map(|status| status.message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failures_are_reduced_to_safe_categories() {
        assert_eq!(
            failure_kind("invalid JSON at synthetic/private/prompt"),
            StatusKind::InvalidProposal
        );
        assert_eq!(
            failure_kind("request changed at /secret/path"),
            StatusKind::StaleRequest
        );
        assert_eq!(failure_kind("cancelled"), StatusKind::Cancelled);
        assert_eq!(
            failure_kind("provider failure"),
            StatusKind::ProviderFailure
        );
        assert_eq!(
            failure_kind("scenario schema rejection"),
            StatusKind::SchemaRejected
        );
        assert_eq!(
            failure_kind("runtime QA synthesis returned no scenarios"),
            StatusKind::EmptyScenarios
        );
        assert_eq!(
            failure_kind("runtime QA scenario count exceeds the request bounds"),
            StatusKind::TooManyScenarios
        );
    }

    #[test]
    fn status_projection_is_bound_to_task_and_run() {
        let mut activity = WorkspaceActivity::default();
        record(
            &mut activity,
            "task-a".into(),
            "run-a".into(),
            StatusKind::InvalidProposal,
        );
        assert_eq!(activity.runtime_qa_scenario_status.len(), 1);
        assert!(
            status_for_request(&activity.runtime_qa_scenario_status, "task-a", "run-a").is_some()
        );
        assert!(
            status_for_request(&activity.runtime_qa_scenario_status, "task-b", "run-a").is_none()
        );
        assert!(
            status_for_request(&activity.runtime_qa_scenario_status, "task-a", "run-b").is_none()
        );
        assert_eq!(
            activity.runtime_qa_scenario_status["task-a"].run_uid,
            "run-a"
        );
        record(
            &mut activity,
            "task-a".into(),
            "run-b".into(),
            StatusKind::StaleRequest,
        );
        assert_eq!(
            activity.runtime_qa_scenario_status["task-a"].run_uid,
            "run-b"
        );
        assert_eq!(activity.runtime_qa_scenario_status.len(), 1);
    }

    #[test]
    fn status_storage_is_bounded_and_messages_are_fixed() {
        let mut activity = WorkspaceActivity::default();
        for index in 0..40 {
            record(
                &mut activity,
                format!("task-{index}"),
                format!("run-{index}"),
                StatusKind::InvalidProposal,
            );
        }
        assert_eq!(activity.runtime_qa_scenario_status.len(), 32);
        assert!(activity.runtime_qa_scenario_status.values().all(|status| {
            status.message.contains("Review the approved criteria")
                && !status.message.contains("/home")
                && !status.message.contains("prompt")
        }));
    }
}
