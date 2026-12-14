use super::{KooladeApp, Screen, input};
use crate::core::lifecycle::{GateDecision, LifecycleStore};

impl KooladeApp {
    pub(in crate::app::root) fn prepare_empty_desktop_qa_fixture(
        &mut self,
        ticket: &str,
        expected_revision: u64,
    ) {
        let result: Result<(), String> = match &mut self.screen {
            Screen::Connected(project) => (|| {
                let (previous, revision, _, _, _, store_root) =
                    input::request_for_ticket(project, ticket)?;
                let lifecycle = LifecycleStore::new(&project.state.planning_store);
                let task = lifecycle
                    .load_task(&previous.parent_task_uid)
                    .map_err(|error| error.to_string())?;
                let qa = task
                    .qa_execution
                    .as_ref()
                    .ok_or("Runtime QA state is unavailable")?;
                let manifest =
                    crate::project_runtime::ProjectRuntimeStore::new(&project.state.planning_store)
                        .load_manifest()
                        .map_err(|error| error.to_string())?
                        .ok_or("The reviewed runtime target manifest is unavailable")?;
                let target_id = previous
                    .target_id
                    .as_deref()
                    .ok_or("The reviewed Runtime QA request has no target identity")?;
                let target = manifest
                    .candidate_targets
                    .iter()
                    .find(|target| target.target_id == target_id)
                    .ok_or("The reviewed Linux Desktop target is no longer available")?;
                if revision != expected_revision
                    || task.revision != expected_revision
                    || qa.request.as_ref() != Some(&previous)
                    || qa.status != crate::core::lifecycle::QaExecutionStatusV1::Pending
                    || qa.dispatch_task_revision.is_some()
                    || previous.relevant_platforms != [crate::runtime_qa::QaPlatform::LinuxDesktop]
                    || previous.runtime_image_profile
                        != Some(crate::execution::docker::images::RuntimeProfile::DesktopQa)
                    || previous.test_data_fixture_ref.is_some()
                    || target.fixture_ref.is_some()
                    || previous.workflow_subject.is_some()
                    || target.app_surface != crate::project_runtime::AppSurface::LinuxDesktop
                    || target.owning_task_id
                        != previous.planning_item_uid.as_deref().unwrap_or_default()
                    || !manifest.is_active_target(
                        previous.planning_item_uid.as_deref().unwrap_or_default(),
                        target_id,
                    )
                    || manifest.source_sha != previous.code_head_sha
                    || task.code_review.as_ref().is_none_or(|review| {
                        review.decision != GateDecision::Approved
                            || review.subject_uid != task.task_uid
                            || review.subject_sha256 != previous.complete_diff_hash
                            || review.author_run_id.as_deref()
                                != Some(previous.author_run_id.as_str())
                            || review.author_session_id.as_deref()
                                != Some(previous.author_session_id.as_str())
                    })
                {
                    return Err("This Runtime QA request is stale or does not meet the reviewed no-fixture Linux Desktop conditions.".into());
                }
                let store = crate::runtime_qa::RuntimeQaStore::new(store_root);
                if store.scenario_proposal_exists(&previous)?
                    || store.approved_scenarios_exist(&previous)?
                {
                    return Err("A scenario proposal or approval already exists; create a fresh reviewed request before changing its fixture.".into());
                }
                let request = crate::runtime_qa::desktop_git_fixture::bind_empty_offline_request(
                    &previous,
                    uuid::Uuid::new_v4().hyphenated().to_string(),
                    uuid::Uuid::new_v4().hyphenated().to_string(),
                )?;
                let request_id = request.qa_run_id.clone();
                lifecycle
                    .queue_runtime_qa(&task.task_uid, task.revision, &request_id, request)
                    .map_err(|error| error.to_string())?;
                Ok(())
            })(),
            Screen::Welcome => {
                Err("Connect a project before preparing a Runtime QA fixture.".into())
            }
        };
        match result {
            Ok(()) => self.toasts.success("Prepared a fresh Runtime QA request for the explicitly selected empty offline synthetic repository. Scenario approval remains separate."),
            Err(error) => self.toasts.warning(error),
        }
    }
}
