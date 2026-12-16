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
        || current.functional_test_evidence != prepared.functional_test_evidence
    {
        return Err(
            "Runtime QA build, target, or artifact set changed during scenario synthesis.".into(),
        );
    }
    let qa = task.qa_execution.as_ref();
    let mut feedback = qa.and_then(|qa| qa.scenario_feedback.clone());
    if let Some(existing) = &feedback
        && existing.len()
            > crate::runtime_qa::scenario_synthesis::QaScenarioSourceEvidenceV1::MAX_FEEDBACK_SOURCE_BYTES
    {
        return Err("Runtime QA scenario feedback exceeds its byte bound.".into());
    }
    if prepared.request.workflow_subject.is_none()
        && let Some(note) = qa.and_then(|qa| qa.scenario_observations.as_ref())
    {
        if note.request_id != prepared.request.qa_run_id
            || note.task_revision.checked_add(1) != Some(task.revision)
        {
            return Err(
                "Runtime QA scenario observations are stale or belong to another run.".into(),
            );
        }
        if note.text.len()
            > crate::runtime_qa::scenario_synthesis::QaScenarioSourceEvidenceV1::MAX_FEEDBACK_SOURCE_BYTES
        {
            return Err("Runtime QA scenario observations exceed their byte bound.".into());
        }
        feedback = Some(match feedback {
            Some(existing) => format!(
                "{existing}{}{observed}",
                crate::runtime_qa::scenario_synthesis::QaScenarioSourceEvidenceV1::OBSERVATIONS_SEPARATOR,
                observed = note.text
            ),
            None => note.text.clone(),
        });
    }
    source_evidence(project, &current)?.with_feedback(feedback)
}

pub(in crate::app::root::tick::activity::runtime_qa) fn source_evidence(
    project: &Project,
    current: &PreparedRequest,
) -> Result<crate::runtime_qa::scenario_synthesis::QaScenarioSourceEvidenceV1, String> {
    use crate::runtime_qa::scenario_synthesis::QaScenarioSourceEvidenceV1;
    let mut evidence = if let Some(path) = current.request.desktop_git_bundle_path()? {
        QaScenarioSourceEvidenceV1::from_git_fixture(
            &current.task_clone,
            &current.artifact_paths,
            &current.build_receipt.artifact_hashes,
            path,
        )
    } else if current.target.app_surface == crate::project_runtime::AppSurface::LinuxDesktop
        && current.request.runtime_image_profile
            == Some(crate::execution::docker::images::RuntimeProfile::DesktopQa)
        && current.request.workflow_subject.is_none()
        && matches!(
            current.request.test_data_fixture_ref.as_deref(),
            None | Some(crate::runtime_qa::desktop_git_fixture::EMPTY_OFFLINE_REFERENCE)
        )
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
    }?;
    if current.request.workflow_subject.is_none()
        && super::approved_requirements::has_references(&current.request.acceptance_criteria)?
    {
        let lifecycle = crate::core::lifecycle::LifecycleStore::new(&project.state.planning_store);
        let task = lifecycle
            .load_task(&current.request.parent_task_uid)
            .map_err(|error| format!("approved lifecycle task is unavailable: {error}"))?;
        let feature = lifecycle
            .load_feature(&current.request.feature_uid)
            .map_err(|error| format!("approved lifecycle feature is unavailable: {error}"))?;
        if task.task_uid != current.request.parent_task_uid
            || task.feature_uid != current.request.feature_uid
            || task.approved_plan_sha256 != current.request.approved_spec_hash
            || !feature
                .task_uids
                .iter()
                .any(|uid| uid == &current.request.parent_task_uid)
            || feature.approved_plan_sha256.as_deref()
                != Some(current.request.approved_spec_hash.as_str())
            || feature.plan_snapshot_sha256.as_deref()
                != Some(current.request.approved_spec_hash.as_str())
        {
            return Err("approved lifecycle feature does not bind this task and plan hash".into());
        }
        let snapshot_uid = feature
            .plan_snapshot_uid
            .as_deref()
            .ok_or_else(|| "approved lifecycle feature has no plan snapshot".to_owned())?;
        let snapshot = crate::core::lifecycle::plan_snapshot::load_persisted(
            &project.state.planning_store,
            snapshot_uid,
        )
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "approved lifecycle plan snapshot is unavailable".to_owned())?;
        let content = super::approved_requirements::evidence(
            &snapshot,
            &current.request.acceptance_criteria,
            &current.request.approved_spec_hash,
            &task.feature_uid,
            &feature.feature_uid,
        )?
        .ok_or_else(|| "referenced approved requirements could not be resolved".to_owned())?;
        evidence = evidence.with_approved_requirement_context(
            current.request.feature_uid.clone(),
            current.request.approved_spec_hash.clone(),
            content,
        )?;
    }
    evidence.with_functional_test_evidence(
        &current.request.code_head_sha,
        &current.functional_test_evidence,
    )
}
