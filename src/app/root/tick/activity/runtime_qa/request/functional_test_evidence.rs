use crate::{
    execution::contract::{ExecutionModeV1, TargetLocation, WorkspaceRef},
    project_runtime::{
        AppTargetV1, ProjectCapabilityManifestV1, ProjectRuntimeStore, RuntimeOperation,
        RuntimeReceiptState,
    },
    runtime_qa::{QaFunctionalTestEvidenceV1, QaRunRequestV1},
};

const MAX_SUPPLEMENTAL_BYTES: usize = 256 * 1024;

mod event_results;
#[cfg(test)]
mod tests;

pub(super) fn collect(
    runtime: &ProjectRuntimeStore<'_>,
    manifest: &ProjectCapabilityManifestV1,
    target: &AppTargetV1,
    workspace: &WorkspaceRef,
    request: &QaRunRequestV1,
) -> Result<Vec<QaFunctionalTestEvidenceV1>, String> {
    let request_task_id = request
        .planning_item_uid
        .as_deref()
        .unwrap_or(&request.parent_task_uid);
    if target.owning_task_id != workspace.task_id
        || manifest.workspace_id != workspace.project_id
        || manifest.source_sha != workspace.source_sha
        || request_task_id != workspace.task_id.as_str()
        || request.code_head_sha != workspace.source_sha
        || request.target_id.as_deref() != Some(target.target_id.as_str())
        || !manifest.is_active_target(&workspace.task_id, &target.target_id)
    {
        return Err(
            "functional test evidence subject no longer matches the selected task target".into(),
        );
    }
    let receipts = runtime
        .receipts_for_task(&workspace.task_id)
        .map_err(|error| format!("task runtime receipts could not be validated: {error}"))?;
    let mut output = Vec::new();
    for recipe_id in &target.test_recipe_refs {
        let Some(recipe) = manifest
            .recipes
            .iter()
            .chain(manifest.user_overrides.iter())
            .find(|recipe| recipe.recipe_id == *recipe_id)
        else {
            continue;
        };
        if !runtime.recipe_is_locally_approved(manifest, target, recipe) {
            continue;
        }
        let Some(receipt) = super::super::recipe_queue::latest_receipt(
            &receipts,
            RuntimeOperation::Test,
            &target.target_id,
            &workspace.source_sha,
            recipe_id,
        ) else {
            continue;
        };
        if !receipt_matches_subject(
            receipt,
            request,
            workspace,
            &target.target_id,
            recipe_id,
            &target.required_dependencies,
        ) {
            continue;
        }
        let Some(execution_id) = receipt.log_reference.as_deref() else {
            continue;
        };
        let Some(record) =
            crate::persistence::execution_records::load(&workspace.task_id, execution_id)?
        else {
            continue;
        };
        if receipt.log_reference.as_deref() != Some(record.execution_id.as_str())
            || !request_dependency_ids_match(request, target, receipt)
            || !execution_matches_recipe(&record, request, workspace, target, recipe)
        {
            continue;
        }
        let Some(named_results) = event_results::named_test_results(&record)? else {
            continue;
        };
        let item = QaFunctionalTestEvidenceV1 {
            task_uid: request.parent_task_uid.clone(),
            complete_diff_hash: request.complete_diff_hash.clone(),
            review_subject_sha256: request.review_subject_sha256.clone(),
            receipt: receipt.clone(),
            approved_dependency_ids: target.required_dependencies.clone(),
            execution_id: execution_id.to_owned(),
            approved_recipe_argv_sha256: approved_argv_sha256(recipe)?,
            named_results,
        };
        let mut bounded = output.clone();
        bounded.push(item.clone());
        if serde_json::to_vec(&bounded).map_or(true, |bytes| bytes.len() > MAX_SUPPLEMENTAL_BYTES) {
            break;
        }
        output.push(item);
    }
    Ok(output)
}

fn receipt_matches_subject(
    receipt: &crate::project_runtime::RuntimeReceiptV1,
    request: &QaRunRequestV1,
    workspace: &WorkspaceRef,
    target_id: &str,
    recipe_id: &str,
    required_dependencies: &[String],
) -> bool {
    receipt_matches_binding(
        receipt,
        &workspace.task_id,
        target_id,
        &workspace.source_sha,
        recipe_id,
        required_dependencies,
    ) && request.complete_diff_hash.len() == 64
        && request.review_subject_sha256.len() == 64
}

fn receipt_matches_binding(
    receipt: &crate::project_runtime::RuntimeReceiptV1,
    task_id: &str,
    target_id: &str,
    source_sha: &str,
    recipe_id: &str,
    required_dependencies: &[String],
) -> bool {
    receipt.validate().is_ok()
        && receipt.operation == RuntimeOperation::Test
        && receipt.task_id == task_id
        && receipt.target_id == target_id
        && receipt.source_sha == source_sha
        && receipt.recipe_id.as_deref() == Some(recipe_id)
        && receipt.state == RuntimeReceiptState::Passed
        && receipt.exit_code == Some(0)
        && uuid::Uuid::parse_str(&receipt.receipt_id)
            .is_ok_and(|parsed| parsed.hyphenated().to_string() == receipt.receipt_id)
        && receipt.log_reference.as_deref().is_some_and(|id| {
            uuid::Uuid::parse_str(id).is_ok_and(|parsed| parsed.hyphenated().to_string() == id)
        })
        && same_ids(required_dependencies, &receipt.prepared_dependency_ids)
}

fn same_ids(left: &[String], right: &[String]) -> bool {
    left.len() == right.len()
        && left.iter().collect::<std::collections::BTreeSet<_>>()
            == right.iter().collect::<std::collections::BTreeSet<_>>()
}

fn request_dependency_ids_match(
    request: &QaRunRequestV1,
    target: &AppTargetV1,
    receipt: &crate::project_runtime::RuntimeReceiptV1,
) -> bool {
    dependency_ids_are_approved(
        &request
            .dependency_cache_refs
            .iter()
            .map(|dependency| dependency.dependency_request_id.as_str())
            .collect::<Vec<_>>(),
        &target.required_dependencies,
        &receipt.prepared_dependency_ids,
    )
}

fn dependency_ids_are_approved(
    request_ids: &[&str],
    approved_ids: &[String],
    prepared_ids: &[String],
) -> bool {
    request_ids.iter().all(|id| {
        approved_ids.iter().any(|approved| approved == id)
            && prepared_ids.iter().any(|prepared| prepared == id)
    })
}

fn execution_cache_refs_match(
    execution: &crate::execution::contract::ExecutionRequestV1,
    request: &QaRunRequestV1,
) -> bool {
    cache_refs_match(
        &execution.dependency_cache_refs,
        &request.dependency_cache_refs,
    )
}

fn cache_refs_match(
    execution_refs: &[crate::execution::contract::DependencyCacheRefV1],
    request_refs: &[crate::runtime_qa::QaDependencyCacheRefV1],
) -> bool {
    let mut execution_refs = execution_refs.to_vec();
    let mut request_refs = request_refs
        .iter()
        .map(|dependency| dependency.cache_ref.clone())
        .collect::<Vec<_>>();
    execution_refs.sort();
    request_refs.sort();
    execution_refs == request_refs
}

fn is_local_execution_target(target: &crate::execution::contract::ExecutionTarget) -> bool {
    target.target_id == "local" && target.location == TargetLocation::Local
}

fn execution_matches_recipe(
    record: &crate::persistence::execution_records::ExecutionRecordV1,
    request: &QaRunRequestV1,
    workspace: &WorkspaceRef,
    target: &AppTargetV1,
    recipe: &crate::project_runtime::ExecutionRecipeV1,
) -> bool {
    let Some(execution) = record.request.as_ref() else {
        return false;
    };
    let Ok(expected_working_directory) = super::workspace_target_path(
        &target.project_relative_root,
        &recipe.working_directory_relative,
    ) else {
        return false;
    };
    let mut expected_argv = vec![recipe.executable_id.clone()];
    expected_argv.extend(recipe.argv.iter().cloned());
    record.task_id == workspace.task_id
        && record.project_id == workspace.project_id
        && record.workspace_source_sha == workspace.source_sha
        && record.execution_id == execution.execution_id
        && record.state == crate::persistence::execution_records::ExecutionRecordStateV1::Succeeded
        && record.cleanup
            == crate::persistence::execution_records::ExecutionCleanupStateV1::Complete
        && record.exit_code == Some(0)
        && record.result.as_ref().is_some_and(|result| {
            result.execution_id == record.execution_id
                && result.exit_code == Some(0)
                && !result.cancelled
                && !result.timed_out
        })
        && record.target_id == execution.target.target_id
        && execution.execution_id == record.execution_id
        && is_local_execution_target(&execution.target)
        && execution.project_id == workspace.project_id
        && execution.task_id == workspace.task_id
        && execution.workspace == *workspace
        && execution.mode == ExecutionModeV1::Verification
        && !execution.private_files_attached
        && execution.argv == expected_argv
        && execution.working_directory_relative == expected_working_directory
        && execution_cache_refs_match(execution, request)
        && target.owning_task_id == workspace.task_id
        && request
            .planning_item_uid
            .as_deref()
            .unwrap_or(&request.parent_task_uid)
            == workspace.task_id.as_str()
}

fn approved_argv_sha256(
    recipe: &crate::project_runtime::ExecutionRecipeV1,
) -> Result<String, String> {
    use sha2::Digest;
    let mut argv = vec![recipe.executable_id.clone()];
    argv.extend(recipe.argv.iter().cloned());
    let bytes = serde_json::to_vec(&argv).map_err(|error| error.to_string())?;
    Ok(format!("{:x}", sha2::Sha256::digest(bytes)))
}
