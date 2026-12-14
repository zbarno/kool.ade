use sha2::Digest as _;

use super::super::super::request::PreparedRequest;
use crate::execution::docker::qa_container::{
    QaContainerUpload, snapshot_selected_files, snapshot_selected_files_with_elf_limit,
};

pub(super) fn prepare_dispatch_artifacts(
    prepared: &PreparedRequest,
    execution_target: crate::runtime_qa::QaExecutionTargetV1,
) -> Result<(crate::runtime_qa::QaRunRequestV1, QaContainerUpload), String> {
    let request = prepared.request.clone();
    request.require_runnable()?;
    let recipe_bytes = serde_json::to_vec(&prepared.startup_recipe)
        .map_err(|error| format!("approved QA startup recipe could not be encoded: {error}"))?;
    let recipe_sha = format!("{:x}", sha2::Sha256::digest(recipe_bytes));
    if recipe_sha != request.startup_recipe_sha256
        || prepared.startup_recipe.recipe_id != request.startup_recipe_ref
    {
        return Err(
            "the approved startup recipe changed after the QA request was persisted".into(),
        );
    }
    let runtime = crate::project_runtime::ProjectRuntimeStore::new(&prepared.planning_store);
    let manifest = runtime
        .load_manifest()
        .map_err(|error| format!("project runtime manifest could not be revalidated: {error}"))?
        .ok_or_else(|| "project runtime manifest disappeared before QA dispatch".to_owned())?;
    super::super::super::request::verify_prepared_candidate(
        &runtime,
        &manifest,
        &request,
        super::super::super::request::PreparedCandidate {
            workspace: &prepared.workspace,
            target: &prepared.target,
            startup_recipe: &prepared.startup_recipe,
            readiness_probe: prepared.readiness_probe.as_ref(),
            artifact_paths: &prepared.artifact_paths,
        },
    )?;
    let test_workspace = crate::execution::contract::WorkspaceRef {
        project_id: prepared.workspace.project_id.clone(),
        task_id: request
            .planning_item_uid
            .clone()
            .unwrap_or_else(|| request.parent_task_uid.clone()),
        source_sha: request.code_head_sha.clone(),
    };
    crate::app::root::tick::activity::runtime_qa::request::verify_functional_test_evidence(
        &runtime,
        &manifest,
        &prepared.target,
        &test_workspace,
        &request,
        &prepared.functional_test_evidence,
    )?;
    let artifact_bundle_sha = super::super::super::request::artifact_bundle_sha256(
        &prepared.artifact_paths,
        &prepared.build_receipt.artifact_hashes,
    )?;
    if artifact_bundle_sha != request.build_artifact_sha256 {
        return Err(
            "prepared Runtime QA request no longer matches its approved build receipt".into(),
        );
    }
    let maximum_bytes = request
        .bounded_limits
        .max_evidence_bytes
        .min(512 * 1024 * 1024) as usize;
    let large_elf_eligibility = super::execution::LargeDesktopElfInputEligibility {
        execution_target,
        workflow_subject_is_none: request.workflow_subject.is_none(),
        runtime_image_profile: request.runtime_image_profile,
        request_fixture_ref: request.test_data_fixture_ref.as_deref(),
        surface: prepared.target.app_surface,
        fixture_ref: prepared.target.fixture_ref.as_deref(),
        platforms: &request.relevant_platforms,
        working_directory: &prepared.startup_recipe.working_directory_relative,
        executable_id: &prepared.startup_recipe.executable_id,
        artifact_paths: &prepared.artifact_paths,
    };
    let (artifact_upload, _snapshot_sha) =
        if super::execution::allows_large_desktop_elf_input(large_elf_eligibility) {
            snapshot_selected_files_with_elf_limit(
                &prepared.task_clone,
                &prepared.artifact_paths,
                &prepared.build_receipt.artifact_hashes,
                maximum_bytes,
                crate::runtime_qa::MAX_VERIFIED_DESKTOP_EXECUTABLE_BYTES.max(maximum_bytes),
            )
        } else {
            snapshot_selected_files(
                &prepared.task_clone,
                &prepared.artifact_paths,
                &prepared.build_receipt.artifact_hashes,
                maximum_bytes,
            )
        }
        .map_err(|error| error.message)?;
    Ok((request, artifact_upload))
}
