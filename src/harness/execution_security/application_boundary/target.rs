mod automatic;
mod remote;

use crate::{
    execution::{
        contract::{ExecutionModeV1, ResourceBudgetV1, TargetPreference},
        docker::images::{RuntimePlanBinding, RuntimeProfile},
        session::ExecutionSession,
    },
    harness::PlanningRequest,
};

use crate::persistence::execution_environment_settings::ExecutionEnvironmentSettings;

#[cfg(test)]
pub(super) fn auto_session_for_retry_test(
    request: &PlanningRequest,
    workspace: crate::execution::contract::WorkspaceRef,
    profile: RuntimeProfile,
    resources: ResourceBudgetV1,
    requirements: crate::persistence::execution_environment_settings::TaskCapabilityRequirements,
    allowed_targets: Vec<TargetPreference>,
    excluded_workers: Vec<String>,
) -> anyhow::Result<ExecutionSession> {
    automatic::auto_session_excluding(
        request,
        workspace,
        profile,
        resources,
        requirements,
        allowed_targets,
        excluded_workers,
    )
}

pub(super) fn connect(
    request: &PlanningRequest,
    workspace: crate::execution::contract::WorkspaceRef,
    profile: RuntimeProfile,
    resources: ResourceBudgetV1,
) -> anyhow::Result<ExecutionSession> {
    let (settings, diagnostic) = crate::persistence::execution_environment_settings::load();
    ensure_settings_available(diagnostic.as_deref())?;
    let preference = selected_preference(&settings, request.task_id.as_deref());
    let requirements = task_capability_requirements(&settings, request.task_id.as_deref());
    let allowed_targets = task_allowed_targets(&settings, request.task_id.as_deref());
    if matches!(preference, TargetPreference::Local) {
        ensure_target_allowed(&preference, &allowed_targets)?;
        ensure_local_capabilities(&requirements)?;
    }
    match preference {
        TargetPreference::Local => {
            ensure_local_capabilities(&requirements)?;
            local_session(request, workspace, profile, resources)
        }
        TargetPreference::Worker(worker_id) => {
            ensure_target_allowed(
                &TargetPreference::Worker(worker_id.clone()),
                &allowed_targets,
            )?;
            remote::remote_session(
                request,
                workspace,
                profile,
                resources,
                &worker_id,
                requirements,
            )
        }
        TargetPreference::Auto => automatic::auto_session_excluding(
            request,
            workspace,
            profile,
            resources,
            requirements,
            allowed_targets,
            Vec::new(),
        ),
    }
}

pub(super) fn connect_tools(
    request: &PlanningRequest,
    workspace: crate::execution::contract::WorkspaceRef,
    required_tools: Vec<String>,
    binding: RuntimePlanBinding,
    resources: ResourceBudgetV1,
) -> anyhow::Result<ExecutionSession> {
    let (settings, diagnostic) = crate::persistence::execution_environment_settings::load();
    ensure_settings_available(diagnostic.as_deref())?;
    let preference = selected_preference(&settings, request.task_id.as_deref());
    let requirements = task_capability_requirements(&settings, request.task_id.as_deref());
    let allowed_targets = task_allowed_targets(&settings, request.task_id.as_deref());
    if matches!(preference, TargetPreference::Local) {
        ensure_local_capabilities(&requirements)?;
    }
    match preference {
        TargetPreference::Local => {
            ensure_local_capabilities(&requirements)?;
            local_session_tools(request, workspace, required_tools, binding, resources)
        }
        TargetPreference::Worker(worker_id) => {
            ensure_target_allowed(
                &TargetPreference::Worker(worker_id.clone()),
                &allowed_targets,
            )?;
            remote::remote_session(
                request,
                workspace,
                representative_profile(&required_tools),
                resources,
                &worker_id,
                requirements,
            )
        }
        TargetPreference::Auto => automatic::auto_session_excluding(
            request,
            workspace,
            representative_profile(&required_tools),
            resources,
            requirements,
            allowed_targets,
            Vec::new(),
        ),
    }
}

/// Non-local targets retain the conventional single locked image contract,
/// so the approved tool set collapses to its dominant tool family (parity
/// with the historical marker-file heuristic).
fn representative_profile(required_tools: &[String]) -> RuntimeProfile {
    if required_tools
        .iter()
        .any(|tool| tool == "cargo" || tool == "rustc")
    {
        RuntimeProfile::Rust
    } else if required_tools
        .iter()
        .any(|tool| tool == "node" || tool == "npm")
    {
        RuntimeProfile::Node
    } else if required_tools
        .iter()
        .any(|tool| tool == "python" || tool == "pip")
    {
        RuntimeProfile::Python
    } else if required_tools.iter().any(|tool| tool == "go") {
        RuntimeProfile::Go
    } else {
        RuntimeProfile::General
    }
}

fn ensure_settings_available(diagnostic: Option<&str>) -> anyhow::Result<()> {
    if let Some(diagnostic) = diagnostic {
        anyhow::bail!("Execution target settings are invalid: {diagnostic}");
    }
    Ok(())
}

fn ensure_target_allowed(
    target: &TargetPreference,
    allowed_targets: &[TargetPreference],
) -> anyhow::Result<()> {
    anyhow::ensure!(
        allowed_targets.is_empty() || allowed_targets.contains(target),
        "Selected execution target is outside this task's allowed target scope"
    );
    Ok(())
}

fn ensure_local_capabilities(
    requirements: &crate::persistence::execution_environment_settings::TaskCapabilityRequirements,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        !requirements.requires_gpu && !requirements.requires_display,
        "Local Docker does not provide the GPU or display capability required by this task"
    );
    Ok(())
}

fn selected_preference(
    settings: &ExecutionEnvironmentSettings,
    task_id: Option<&str>,
) -> TargetPreference {
    task_id
        .and_then(|task_id| settings.task_targets.get(task_id))
        .cloned()
        .unwrap_or_else(|| settings.default_target.clone())
}

pub(super) fn ensure_local_planner_reference_route(
    request: &PlanningRequest,
) -> anyhow::Result<()> {
    let (settings, diagnostic) = crate::persistence::execution_environment_settings::load();
    ensure_settings_available(diagnostic.as_deref())?;
    anyhow::ensure!(
        matches!(
            selected_preference(&settings, request.task_id.as_deref()),
            TargetPreference::Local
        ),
        "Selected Planner reference cannot be attached to a remote or automatic execution route"
    );
    Ok(())
}

fn task_capability_requirements(
    settings: &ExecutionEnvironmentSettings,
    task_id: Option<&str>,
) -> crate::persistence::execution_environment_settings::TaskCapabilityRequirements {
    task_id
        .and_then(|task_id| settings.task_capabilities.get(task_id))
        .copied()
        .unwrap_or_default()
}

fn task_allowed_targets(
    settings: &ExecutionEnvironmentSettings,
    task_id: Option<&str>,
) -> Vec<TargetPreference> {
    task_id
        .and_then(|task_id| settings.task_allowed_targets.get(task_id))
        .cloned()
        .unwrap_or_default()
}

fn can_fallback_for_preference(preference: &TargetPreference, local_eligible: bool) -> bool {
    matches!(preference, TargetPreference::Auto) && local_eligible
}

fn local_session(
    request: &PlanningRequest,
    workspace: crate::execution::contract::WorkspaceRef,
    profile: RuntimeProfile,
    resources: ResourceBudgetV1,
) -> anyhow::Result<ExecutionSession> {
    ExecutionSession::connect_local_with_destination_sha_and_authorization(
        workspace,
        &request.repo_root,
        ExecutionModeV1::Implementation,
        profile,
        super::construction::assigned_access::planner_local_resource_budget(
            request,
            &crate::persistence::state_root().join("projects"),
            resources,
        ),
        request.destination_sha.clone(),
        request.authorization_verifier.clone(),
    )
    .map_err(|error| {
        anyhow::anyhow!(
            "Docker implementation session unavailable: {}",
            error.message
        )
    })
}

fn local_session_tools(
    request: &PlanningRequest,
    workspace: crate::execution::contract::WorkspaceRef,
    required_tools: Vec<String>,
    binding: RuntimePlanBinding,
    resources: ResourceBudgetV1,
) -> anyhow::Result<ExecutionSession> {
    ExecutionSession::connect_local_with_destination_tools_authorization(
        workspace,
        &request.repo_root,
        ExecutionModeV1::Implementation,
        &required_tools,
        super::construction::assigned_access::planner_local_resource_budget(
            request,
            &crate::persistence::state_root().join("projects"),
            resources,
        ),
        request.destination_sha.clone(),
        request.authorization_verifier.clone(),
        Some(binding),
    )
    .map_err(|error| {
        anyhow::anyhow!(
            "Docker implementation session unavailable: {}",
            error.message
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn representative_profile_tracks_the_dominant_tool_family() {
        use RuntimeProfile::*;
        assert_eq!(
            representative_profile(&["cargo".to_owned(), "rustc".to_owned(), "node".to_owned()]),
            Rust
        );
        assert_eq!(
            representative_profile(&["node".to_owned(), "npm".to_owned()]),
            Node
        );
        assert_eq!(representative_profile(&["python".to_owned()]), Python);
        assert_eq!(representative_profile(&["go".to_owned()]), Go);
        assert_eq!(representative_profile(&["git".to_owned()]), General);
        assert_eq!(representative_profile(&[]), General);
    }

    #[test]
    fn explicit_worker_never_has_local_fallback() {
        assert!(!can_fallback_for_preference(
            &TargetPreference::Worker("worker-x".into()),
            true
        ));
    }

    #[test]
    fn auto_fallback_requires_local_eligibility() {
        assert!(can_fallback_for_preference(&TargetPreference::Auto, true));
        assert!(!can_fallback_for_preference(&TargetPreference::Auto, false));
    }

    #[test]
    fn local_target_rejects_unavailable_task_capabilities() {
        let requirements =
            crate::persistence::execution_environment_settings::TaskCapabilityRequirements {
                requires_gpu: false,
                requires_display: true,
            };
        assert!(ensure_local_capabilities(&requirements).is_err());
    }

    #[test]
    fn task_capability_requirements_are_selected_by_stable_task_id() {
        let requirements =
            crate::persistence::execution_environment_settings::TaskCapabilityRequirements {
                requires_gpu: true,
                requires_display: false,
            };
        let settings = ExecutionEnvironmentSettings {
            task_capabilities: [("task-123".into(), requirements)].into(),
            ..ExecutionEnvironmentSettings::default()
        };
        assert_eq!(
            task_capability_requirements(&settings, Some("task-123")),
            requirements
        );
        assert_eq!(
            task_capability_requirements(&settings, Some("another-task")),
            Default::default()
        );
    }

    #[test]
    fn task_target_constraints_are_selected_by_stable_task_id() {
        let allowed = vec![TargetPreference::Worker("worker-east".into())];
        let settings = ExecutionEnvironmentSettings {
            task_allowed_targets: [("task-123".into(), allowed.clone())].into(),
            ..ExecutionEnvironmentSettings::default()
        };
        assert_eq!(task_allowed_targets(&settings, Some("task-123")), allowed);
        assert!(task_allowed_targets(&settings, Some("another-task")).is_empty());
    }

    #[test]
    fn task_target_overrides_default_only_for_that_task() {
        let settings = ExecutionEnvironmentSettings {
            schema_version: 1,
            default_target: TargetPreference::Local,
            task_targets: [(
                "task-123".to_owned(),
                TargetPreference::Worker("worker-healthy".into()),
            )]
            .into(),
            task_capabilities: Default::default(),
            task_allowed_targets: Default::default(),
        };

        assert_eq!(
            selected_preference(&settings, Some("task-123")),
            TargetPreference::Worker("worker-healthy".into())
        );
        assert_eq!(
            selected_preference(&settings, Some("task-other")),
            TargetPreference::Local
        );
        assert_eq!(
            selected_preference(&settings, None),
            TargetPreference::Local
        );
    }

    #[test]
    fn invalid_target_settings_block_execution_instead_of_falling_back() {
        let error = ensure_settings_available(Some("invalid settings"))
            .expect_err("unknown task capability requirements must block execution");
        assert!(
            error
                .to_string()
                .contains("Execution target settings are invalid")
        );
        assert!(ensure_settings_available(None).is_ok());
    }

    #[test]
    fn task_target_allowlist_restricts_local_and_worker_routes() {
        let allowed = vec![TargetPreference::Worker("worker-east".into())];
        assert!(ensure_target_allowed(&TargetPreference::Local, &allowed).is_err());
        assert!(
            ensure_target_allowed(&TargetPreference::Worker("worker-west".into()), &allowed)
                .is_err()
        );
        assert!(ensure_target_allowed(&allowed[0], &allowed).is_ok());
        assert!(ensure_target_allowed(&TargetPreference::Local, &[]).is_ok());
    }
}
