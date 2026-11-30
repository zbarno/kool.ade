use crate::{
    app::session::Project,
    core::{implementation::Implementation, lifecycle::TaskRecord},
    execution::docker::images::{ImageLock, RuntimeProfile},
    project_runtime::{
        AppSurface, AppTargetV1, ProjectRuntimeStore, RuntimeReceiptState, RuntimeReceiptV1,
    },
    runtime_qa::QaRunRequestV1,
};
mod artifact;
mod provenance;
mod targets;
pub(super) use provenance::{verify_prepared_candidate, verify_provenance_for_request};
pub(super) use targets::{
    latest_start_receipt, latest_successful_build_receipt, selected_headless_target,
    supports_qa_surface, workspace_target_path,
};
mod task_spec;
mod validated;
pub(super) use artifact::artifact_bundle_sha256;
use artifact::recipe_sha256;
use validated::from_reviewed_task;

/// Build from reviewed lifecycle state, persisted task text, a verified head,
/// approved target, successful build receipt, and exact artifact hashes.
pub(super) struct ReviewedTaskInputs<'a> {
    pub task: &'a TaskRecord,
    pub request_task_revision: u64,
    pub task_text: &'a str,
    pub implementation: &'a Implementation,
    pub target: &'a AppTargetV1,
    pub startup_recipe_sha256: &'a str,
    pub build: &'a RuntimeReceiptV1,
    pub artifact_paths: &'a [String],
    pub driver_profile_version: &'a str,
    pub dependency_cache_refs: &'a [(String, crate::execution::contract::DependencyCacheRefV1)],
}

pub(super) struct PreparedRequest {
    pub request: QaRunRequestV1,
    pub task_clone: std::path::PathBuf,
    pub planning_store: crate::artifacts::planning_store::PlanningStore,
    pub workspace: crate::execution::contract::WorkspaceRef,
    pub target: AppTargetV1,
    pub startup_recipe: crate::project_runtime::ExecutionRecipeV1,
    pub build_receipt: RuntimeReceiptV1,
    pub artifact_paths: Vec<String>,
    pub readiness_probe: Option<crate::project_runtime::ReadinessProbeV1>,
    pub task_routes:
        std::collections::BTreeMap<String, crate::persistence::harness_settings::WorkRoute>,
}

pub(super) struct PreparedCandidate<'a> {
    pub(super) workspace: &'a crate::execution::contract::WorkspaceRef,
    pub(super) target: &'a AppTargetV1,
    pub(super) startup_recipe: &'a crate::project_runtime::ExecutionRecipeV1,
    pub(super) readiness_probe: Option<&'a crate::project_runtime::ReadinessProbeV1>,
    pub(super) artifact_paths: &'a [String],
}

pub(super) fn scenario_synthesis_evidence(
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
    if let Some(path) = current.request.desktop_git_bundle_path()? {
        return crate::runtime_qa::scenario_synthesis::QaScenarioSourceEvidenceV1::from_git_fixture(
            &current.task_clone,
            &current.artifact_paths,
            &current.build_receipt.artifact_hashes,
            path,
        );
    }
    crate::runtime_qa::scenario_synthesis::QaScenarioSourceEvidenceV1::from_prepared(
        &current.task_clone,
        &current.artifact_paths,
        &current.build_receipt.artifact_hashes,
    )
}

pub(super) fn request_task_revision(task: &TaskRecord) -> u64 {
    let Some(execution) = task.qa_execution.as_ref() else {
        return task.revision;
    };
    if execution.request.is_none() {
        return task.revision;
    }
    execution
        .request_task_revision
        .or_else(|| {
            execution
                .dispatch_task_revision
                .and_then(|revision| revision.checked_sub(1))
        })
        // Older lifecycle records did not persist the request-creation
        // revision. A queued request event is the only revision change in
        // Pending, and dispatch adds one further revision in Running.
        .or_else(|| task.revision.checked_sub(1))
        .unwrap_or(task.revision)
}

/// Resolve request inputs only from persisted task, review, runtime target,
/// build receipt, selected artifact snapshot, and explicit scenario approval.
pub(super) fn prepare(project: &Project, task: &TaskRecord) -> Result<PreparedRequest, String> {
    prepare_at_revision(project, task, request_task_revision(task))
}

pub(super) fn prepare_new_request(
    project: &Project,
    task: &TaskRecord,
) -> Result<PreparedRequest, String> {
    prepare_at_revision(project, task, task.revision)
}

fn prepare_at_revision(
    project: &Project,
    task: &TaskRecord,
    request_task_revision: u64,
) -> Result<PreparedRequest, String> {
    let planning_item_uid = task
        .planning_item_uid
        .as_deref()
        .ok_or_else(|| "lifecycle QA task is not bound to a planning item".to_owned())?;
    let document = project
        .task_documents
        .iter()
        .find(|document| {
            document
                .metadata
                .as_ref()
                .is_some_and(|metadata| metadata.uid == planning_item_uid)
        })
        .ok_or_else(|| "the exact persisted task document is unavailable".to_owned())?;
    let implementation = project
        .implementation_states
        .get(&document.path)
        .ok_or_else(|| "the verified task clone is unavailable".to_owned())?;
    let runtime = ProjectRuntimeStore::new(&project.state.planning_store);
    let manifest = runtime
        .load_manifest()
        .map_err(|error| format!("project runtime manifest could not be validated: {error}"))?
        .ok_or_else(|| "the project has no approved runtime capability manifest".to_owned())?;
    let target = manifest
        .candidate_targets
        .iter()
        .find(|target| {
            target.owning_task_id == planning_item_uid
                && manifest.is_active_target(planning_item_uid, &target.target_id)
                && supports_qa_surface(target.app_surface)
        })
        .ok_or_else(|| "the manifest has no supported target for this exact task".to_owned())?;
    let runtime = ProjectRuntimeStore::new(&project.state.planning_store);
    verify_provenance_for_request(&runtime, &manifest, target)?;
    let recipe = manifest
        .recipes
        .iter()
        .chain(manifest.user_overrides.iter())
        .find(|recipe| Some(recipe.recipe_id.as_str()) == target.start_recipe_ref.as_deref())
        .ok_or_else(|| "the approved target startup recipe is missing".to_owned())?;
    if !runtime.recipe_is_locally_approved(&manifest, target, recipe) {
        return Err("the target startup recipe has no explicit user approval".into());
    }
    let build_recipe = manifest
        .recipes
        .iter()
        .chain(manifest.user_overrides.iter())
        .find(|recipe| Some(recipe.recipe_id.as_str()) == target.build_recipe_ref.as_deref())
        .ok_or_else(|| "the approved target build recipe is missing".to_owned())?;
    if !runtime.recipe_is_locally_approved(&manifest, target, build_recipe) {
        return Err("the target build recipe has no explicit user approval".into());
    }
    let build_receipts = runtime
        .receipts_for_task(planning_item_uid)
        .map_err(|error| format!("task runtime receipts could not be validated: {error}"))?;
    let build = latest_successful_build_receipt(
        &build_receipts,
        &target.target_id,
        implementation.verified_head.as_deref().unwrap_or_default(),
        target.build_recipe_ref.as_deref().unwrap_or_default(),
    )
    .ok_or_else(|| {
        "no successful build receipt exists for the verified task head and target".to_owned()
    })?;
    let start_recipe_id = target
        .start_recipe_ref
        .as_deref()
        .ok_or_else(|| "the approved target has no startup recipe".to_owned())?;
    if target.readiness_probe_ref.is_none() {
        return Err("the approved target has no readiness probe".into());
    }
    let start = latest_start_receipt(
        &build_receipts,
        planning_item_uid,
        &target.target_id,
        &build.source_sha,
        start_recipe_id,
    )
    .ok_or_else(|| {
        "no successful start/readiness receipt exists for the verified task head and target"
            .to_owned()
    })?;
    if start.state != RuntimeReceiptState::Passed || start.exit_code != Some(0) {
        return Err("the latest start/readiness receipt did not pass".into());
    }
    if start.artifact_hashes != build.artifact_hashes {
        return Err(
            "the successful start receipt does not match the approved build artifacts".into(),
        );
    }
    let artifact_ref = target
        .artifact_spec_ref
        .as_deref()
        .ok_or_else(|| "the approved target has no artifact allowlist".to_owned())?;
    let target_artifact_paths = manifest
        .artifact_specs
        .get(artifact_ref)
        .ok_or_else(|| "the target artifact allowlist is missing".to_owned())?;
    let artifact_paths = target_artifact_paths
        .iter()
        .map(|path| workspace_target_path(&target.project_relative_root, path))
        .collect::<Result<Vec<_>, _>>()?;
    let mut startup_recipe = recipe.clone();
    startup_recipe.working_directory_relative = workspace_target_path(
        &target.project_relative_root,
        &recipe.working_directory_relative,
    )?;
    let profile = match target.app_surface {
        AppSurface::Web | AppSurface::HeadlessService => RuntimeProfile::BrowserQa,
        AppSurface::LinuxDesktop => RuntimeProfile::DesktopQa,
        _ => return Err("the target platform has no supported QA profile".into()),
    };
    let profile_key = match profile {
        RuntimeProfile::BrowserQa => "browser_qa",
        RuntimeProfile::DesktopQa => "desktop_qa",
        _ => return Err("the selected image profile is not a QA profile".into()),
    };
    let lock = ImageLock::bundled().map_err(|error| error.message)?;
    let driver_version = lock
        .profiles
        .get(profile_key)
        .and_then(|images| images.first())
        .and_then(|image| image.tool_versions.get("driver"))
        .ok_or({
            format!(
                "the approved {profile_key} image profile has no reviewed driver version; build and review the pinned QA image, then retry"
            )
        })?;
    let workspace_project_id = implementation
        .workspace_uid
        .as_deref()
        .ok_or_else(|| "runtime QA task clone has no workspace identity".to_owned())?;
    let dependency_cache_refs = super::prerequisites::selected_broker_cache_refs(
        target,
        task,
        workspace_project_id,
        project.activity.tasks.get(&document.path),
    );
    let request = from_reviewed_task(ReviewedTaskInputs {
        task,
        request_task_revision,
        task_text: &document.text,
        implementation,
        target,
        startup_recipe_sha256: &recipe_sha256(&startup_recipe)?,
        build,
        artifact_paths: &artifact_paths,
        driver_profile_version: driver_version,
        dependency_cache_refs: &dependency_cache_refs,
    })?;
    let readiness_probe = target
        .readiness_probe_ref
        .as_ref()
        .and_then(|reference| manifest.readiness_probes.get(reference))
        .cloned();
    let workspace = crate::execution::contract::WorkspaceRef {
        project_id: implementation
            .workspace_uid
            .clone()
            .ok_or_else(|| "runtime QA task clone has no workspace identity".to_owned())?,
        task_id: task.task_uid.clone(),
        source_sha: request.code_head_sha.clone(),
    };
    workspace
        .validate()
        .map_err(|_| "runtime QA workspace identity is invalid".to_owned())?;
    Ok(PreparedRequest {
        request,
        task_clone: implementation.task_repository.clone(),
        planning_store: project.state.planning_store.clone(),
        workspace,
        target: target.clone(),
        startup_recipe,
        build_receipt: build.clone(),
        artifact_paths: artifact_paths.clone(),
        readiness_probe,
        task_routes: document
            .metadata
            .as_ref()
            .map(|metadata| metadata.routing_overrides.clone())
            .unwrap_or_default(),
    })
}

#[cfg(test)]
#[path = "request_tests.rs"]
mod tests;
