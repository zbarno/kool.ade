use super::ToolAccess;
use crate::harness::{ExecutionMode, PlanningRequest};

pub(super) fn requested_access(
    request: &PlanningRequest,
    projects_root: &std::path::Path,
) -> anyhow::Result<ToolAccess> {
    if !matches!(
        request.mode,
        ExecutionMode::Planning | ExecutionMode::TaskGeneration
    ) {
        return Ok(request.mode.tool_access());
    }

    match (
        request.task_id.as_deref(),
        request.execution_workspace.as_ref(),
    ) {
        (None, None) => Ok(request.mode.tool_access()),
        (Some(task_id), Some(workspace)) => {
            workspace.validate()?;
            anyhow::ensure!(
                task_id == workspace.task_id,
                "assigned planning task and workspace identities do not match"
            );
            if crate::execution::docker::backend::OwnedTaskWorkspaceResolver::is_task_clone_path(
                projects_root,
                &request.repo_root,
            ) {
                Ok(ToolAccess::BoundedImplementation)
            } else {
                // Existing source workspaces remain pinned, read-only evidence.
                // Full developer tools are available only in an app-owned clone.
                Ok(request.mode.tool_access())
            }
        }
        _ => anyhow::bail!(
            "assigned planning repository access requires matching task and workspace identities"
        ),
    }
}

pub(super) fn is_assigned_planner_source_inspection(
    request: &PlanningRequest,
    projects_root: &std::path::Path,
) -> bool {
    request.mode == ExecutionMode::Planning
        && request.investigation_authorization.is_none()
        && request.computer_use.is_none()
        && request.review_identity.is_none()
        && request
            .prompt_manifest
            .as_ref()
            .is_some_and(|manifest| {
                manifest.role_version == "planner/v8"
                    && manifest.privilege_profile
                        == "assigned_task_workspace; bounded_repository_tools; propose_typed_actions_only"
            })
        && matches!(
            (request.task_id.as_deref(), request.execution_workspace.as_ref()),
            (Some(task_id), Some(workspace))
                if task_id == workspace.task_id
                    && workspace.validate().is_ok()
                    && crate::execution::docker::backend::OwnedTaskWorkspaceResolver::is_task_clone_path(
                        projects_root,
                        &request.repo_root,
                    )
        )
}

pub(in crate::harness::execution_security::application_boundary) fn planner_local_resource_budget(
    request: &PlanningRequest,
    projects_root: &std::path::Path,
    mut budget: crate::execution::contract::ResourceBudgetV1,
) -> crate::execution::contract::ResourceBudgetV1 {
    if is_assigned_planner_source_inspection(request, projects_root) {
        // Planner readiness reads assigned source using the existing mediated
        // tool surface. Keep this specific local assessment lightweight.
        budget.cpu_millis = budget.cpu_millis.min(1_000);
        budget.memory_bytes = budget.memory_bytes.min(1024 * 1024 * 1024);
    }
    budget
}

pub(super) fn read_only_resource_budget(
    request: &PlanningRequest,
) -> crate::execution::contract::ResourceBudgetV1 {
    let mut budget = super::default_resource_budget(request.task_id.as_deref());
    if request.review_identity.is_some() {
        budget.cpu_millis = budget.cpu_millis.min(1_000);
        budget.memory_bytes = budget.memory_bytes.min(1024 * 1024 * 1024);
    }
    budget
}
