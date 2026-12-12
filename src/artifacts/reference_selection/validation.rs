use super::{MAX_IMPORTED_REFERENCE_BYTES, PlannerReferenceBinding, SelectedReferenceSnapshot};
use sha2::{Digest, Sha256};

pub(super) fn snapshot(
    relative_path: &str,
    bytes: &[u8],
    binding: PlannerReferenceBinding,
    generation: Option<uuid::Uuid>,
) -> Result<SelectedReferenceSnapshot, String> {
    if bytes.len() > MAX_IMPORTED_REFERENCE_BYTES {
        return Err("Selected import exceeds the 256 KiB Planner reference limit".into());
    }
    let content =
        std::str::from_utf8(bytes).map_err(|_| "Selected import is not UTF-8 text".to_owned())?;
    if content.contains('\0') {
        return Err("Selected import contains unsupported binary text".into());
    }
    Ok(SelectedReferenceSnapshot {
        schema_version: 1,
        generation: generation.unwrap_or_else(uuid::Uuid::new_v4),
        relative_path: relative_path.to_owned(),
        byte_len: bytes.len(),
        sha256: format!("{:x}", Sha256::digest(bytes)),
        binding,
    })
}

pub(super) fn valid_binding(binding: &PlannerReferenceBinding) -> bool {
    let mut workspace = binding.workspace_id.split(':');
    let project_id = binding.project_id.hyphenated().to_string();
    let workspace_matches = workspace.next() == Some(project_id.as_str())
        && workspace.next() == Some(binding.task_id.as_str())
        && workspace
            .next()
            .is_some_and(crate::execution::contract::is_valid_sha)
        && workspace.next().is_none();
    !binding.task_id.trim().is_empty()
        && !binding.workspace_id.trim().is_empty()
        && !binding.feature_uid.trim().is_empty()
        && !binding.feature_id.trim().is_empty()
        && !binding.spec_revision.trim().is_empty()
        && binding.task_id.len() <= 256
        && binding.workspace_id.len() <= 512
        && binding.feature_uid.len() <= 256
        && binding.feature_id.len() <= 256
        && binding.spec_revision.len() <= 256
        && !binding.task_id.chars().any(char::is_control)
        && !binding.workspace_id.chars().any(char::is_control)
        && !binding.feature_uid.chars().any(char::is_control)
        && workspace_matches
        && !binding.feature_id.chars().any(char::is_control)
        && !binding.spec_revision.chars().any(char::is_control)
        && binding.plan_revision.as_ref().is_none_or(|revision| {
            !revision.trim().is_empty()
                && revision.len() <= 256
                && !revision.chars().any(char::is_control)
        })
}
