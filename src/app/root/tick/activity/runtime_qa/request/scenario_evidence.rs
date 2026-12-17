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
    if !super::provenance::fixture_matches_target(&current.request, &current.target)? {
        return Err("prepared Runtime QA fixture differs from its approved target".into());
    }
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
        && matches!(
            current.target.fixture_ref.as_deref(),
            None | Some(crate::runtime_qa::desktop_git_fixture::EMPTY_OFFLINE_REFERENCE)
        )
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        app::root::tick::activity::runtime_qa::request::PreparedRequest,
        artifacts::planning_store::{PlanningStore, StoreMode},
        project_runtime::{
            AppSurface, AppTargetV1, ExecutionRecipeV1, NetworkRequirement, ReadinessProbeV1,
            RuntimeOperation, RuntimeReceiptState, RuntimeReceiptV1, TargetCapabilityState,
        },
        runtime_qa::{QaPlatform, desktop_git_fixture::EMPTY_OFFLINE_REFERENCE},
    };
    use sha2::Digest;

    #[test]
    fn explicit_empty_fixture_target_selects_receipt_bound_desktop_executable_evidence() {
        let project_root = tempfile::tempdir().unwrap();
        let private_state = tempfile::tempdir().unwrap();
        let task_clone = tempfile::tempdir().unwrap();
        let planning = PlanningStore::new(
            uuid::Uuid::new_v4(),
            private_state.path(),
            StoreMode::ManagedLocal,
        );
        let mut project = crate::app::session::test_support::project_from(project_root.path());
        project.state.planning_store = planning.clone();
        let (_, mut request, _) = crate::app::root::tick::activity::runtime_qa::test_support::dispatch_fixture::queued_task(
            &crate::core::lifecycle::LifecycleStore::new(&planning),
        );
        request.relevant_platforms = vec![QaPlatform::LinuxDesktop];
        request.planning_item_uid = Some("synthetic-planning-item".into());
        request.runtime_image_profile =
            Some(crate::execution::docker::images::RuntimeProfile::DesktopQa);
        request.test_data_fixture_ref = Some(EMPTY_OFFLINE_REFERENCE.into());

        let executable_path = "dist/bin/app".to_owned();
        let executable = vec![0x7f, b'E', b'L', b'F']
            .into_iter()
            .chain(std::iter::repeat_n(0x5a, 20 * 1024))
            .collect::<Vec<_>>();
        std::fs::create_dir_all(task_clone.path().join("dist/bin")).unwrap();
        std::fs::write(task_clone.path().join(&executable_path), &executable).unwrap();
        let executable_sha = format!("{:x}", sha2::Sha256::digest(&executable));
        let target = AppTargetV1 {
            target_id: request.target_id.clone().unwrap(),
            owning_task_id: request.planning_item_uid.clone().unwrap(),
            repository_id: "synthetic-repo".into(),
            app_surface: AppSurface::LinuxDesktop,
            project_relative_root: ".".into(),
            build_recipe_ref: Some("approved-build".into()),
            test_recipe_refs: Vec::new(),
            start_recipe_ref: Some("approved-start".into()),
            readiness_probe_ref: Some("approved-ready".into()),
            artifact_spec_ref: Some("approved-artifacts".into()),
            fixture_ref: Some(EMPTY_OFFLINE_REFERENCE.into()),
            required_dependencies: Vec::new(),
            supported_driver_ids: Vec::new(),
            port_needs: Vec::new(),
            environment_policy_ref: "default-deny".into(),
            capability_state: TargetCapabilityState::ReadyButUntested,
        };
        let prepared = PreparedRequest {
            request,
            functional_test_evidence: Vec::new(),
            task_clone: task_clone.path().to_owned(),
            planning_store: planning,
            workspace: crate::execution::contract::WorkspaceRef {
                project_id: uuid::Uuid::new_v4().to_string(),
                task_id: uuid::Uuid::new_v4().to_string(),
                source_sha: "a".repeat(40),
            },
            target,
            startup_recipe: ExecutionRecipeV1 {
                schema_version: 1,
                recipe_id: "approved-start".into(),
                source: crate::project_runtime::RecipeSource::UserApproved,
                working_directory_relative: "dist".into(),
                executable_id: "bin/app".into(),
                argv: Vec::new(),
                allowed_env_keys: Vec::new(),
                allowed_output_paths: Vec::new(),
                timeout_seconds: 30,
                expected_exit_codes: vec![0],
                expected_artifacts: Vec::new(),
                cache_scope: None,
                prerequisite_tool_ids: Vec::new(),
                network_requirement: NetworkRequirement::Denied,
                evidence_refs: Vec::new(),
            },
            build_receipt: RuntimeReceiptV1 {
                schema_version: 1,
                receipt_id: uuid::Uuid::new_v4().to_string(),
                operation: RuntimeOperation::Build,
                task_id: "synthetic-task".into(),
                target_id: "synthetic-target".into(),
                source_sha: "a".repeat(40),
                recipe_id: Some("approved-build".into()),
                state: RuntimeReceiptState::Passed,
                exit_code: Some(0),
                artifact_hashes: [(executable_path.clone(), executable_sha)].into(),
                prepared_dependency_ids: Vec::new(),
                log_reference: None,
                observed_at_unix_ms: 1,
            },
            artifact_paths: vec![executable_path.clone()],
            readiness_probe: Some(ReadinessProbeV1::ProcessAlive {
                executable_id: "bin/app".into(),
            }),
            task_routes: Default::default(),
        };

        let evidence = source_evidence(&project, &prepared).unwrap();
        assert_eq!(evidence.artifacts[0].path, executable_path);
        assert!(
            evidence.artifacts[0]
                .content
                .contains("passing Linux Desktop build receipt binds the startup executable")
        );

        let mut mismatched = prepared;
        mismatched.target.fixture_ref = Some("git-empty-offline-v2".into());
        assert!(source_evidence(&project, &mismatched).is_err());
    }
}
