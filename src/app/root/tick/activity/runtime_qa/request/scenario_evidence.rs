use super::*;
pub(in crate::app::root::tick::activity::runtime_qa) fn scenario_synthesis_evidence(
    project: &Project,
    task: &TaskRecord,
    prepared: &PreparedRequest,
) -> Result<crate::runtime_qa::scenario_synthesis::QaScenarioSourceEvidenceV1, String> {
    let current = prepare(project, task)?;
    if current.request != prepared.request
        || current.build_receipt != prepared.build_receipt
        || current.target != prepared.target
        || current.artifact_paths != prepared.artifact_paths
    {
        return Err(
            "Runtime QA build, target, or artifact set changed during scenario synthesis.".into(),
        );
    }
    source_evidence(&current)?.with_feedback(
        task.qa_execution
            .as_ref()
            .and_then(|qa| qa.scenario_feedback.clone()),
    )
}

pub(in crate::app::root::tick::activity::runtime_qa) fn source_evidence(
    current: &PreparedRequest,
) -> Result<crate::runtime_qa::scenario_synthesis::QaScenarioSourceEvidenceV1, String> {
    use crate::runtime_qa::scenario_synthesis::QaScenarioSourceEvidenceV1;
    if let Some(path) = current.request.desktop_git_bundle_path()? {
        QaScenarioSourceEvidenceV1::from_git_fixture(
            &current.task_clone,
            &current.artifact_paths,
            &current.build_receipt.artifact_hashes,
            path,
        )
    } else if current.target.app_surface == crate::project_runtime::AppSurface::LinuxDesktop
        && current.request.runtime_image_profile
            == Some(crate::execution::docker::images::RuntimeProfile::DesktopQa)
        && current.request.test_data_fixture_ref.is_none()
        && current.target.fixture_ref.is_none()
        && current.request.relevant_platforms == [crate::runtime_qa::QaPlatform::LinuxDesktop]
        && current.artifact_paths.len() == 1
    {
        let executable_id = match current.readiness_probe.as_ref() {
            Some(
                crate::project_runtime::ReadinessProbeV1::ProcessAlive { executable_id }
                | crate::project_runtime::ReadinessProbeV1::PrivateDisplayProcessAlive {
                    executable_id,
                },
            ) if executable_id == &current.startup_recipe.executable_id => executable_id,
            _ => return Err("Desktop QA startup executable identity is unavailable".into()),
        };
        let container_path =
            crate::app::root::tick::activity::runtime_qa::worker::desktop_artifact_executable(
                &current.startup_recipe.working_directory_relative,
                executable_id,
                &current.artifact_paths,
            )?;
        let relative = container_path
            .strip_prefix("/workspace/")
            .ok_or("Desktop QA startup executable is not workspace-relative")?;
        if let Some(evidence) = QaScenarioSourceEvidenceV1::from_desktop_executable(
            &current.task_clone,
            relative,
            &current.artifact_paths,
            &current.build_receipt.artifact_hashes,
        )? {
            Ok(evidence)
        } else {
            QaScenarioSourceEvidenceV1::from_prepared(
                &current.task_clone,
                &current.artifact_paths,
                &current.build_receipt.artifact_hashes,
            )
        }
    } else {
        QaScenarioSourceEvidenceV1::from_prepared(
            &current.task_clone,
            &current.artifact_paths,
            &current.build_receipt.artifact_hashes,
        )
    }
}
