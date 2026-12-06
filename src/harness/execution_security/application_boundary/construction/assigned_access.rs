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
