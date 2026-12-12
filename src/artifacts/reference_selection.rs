//! Exact, operator-selected imported-reference snapshot bound to one Planner target.
//!
//! The record is private local operational state, never project Git.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::sync::Arc;

use crate::artifacts::planning_store::PlanningStore;

const RECORDS: &str = "state/planner-reference_selections";
const MAX_SELECTION_RECORD_BYTES: usize = 4096;
const MAX_SELECTION_DIRECTORY_ENTRIES: usize = 1024;
pub const MAX_IMPORTED_REFERENCE_BYTES: usize = 256 * 1024;

mod filesystem;
mod lease;
mod validation;
use filesystem::{read_bounded_import, read_bounded_relative, validate_import_path};
pub use lease::{
    MAX_REFERENCE_CHUNK_BYTES, PlannerReferenceChunk, PlannerReferenceChunkRequest,
    PlannerReferenceLease,
};
use validation::{snapshot, valid_binding};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlannerReferenceBinding {
    pub project_id: uuid::Uuid,
    pub workspace_id: String,
    pub task_id: String,
    pub feature_uid: String,
    pub feature_id: String,
    pub spec_revision: String,
    pub plan_revision: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SelectedReferenceSnapshot {
    pub schema_version: u32,
    /// Fresh per-selection fencing token, including same-byte reselections.
    pub generation: uuid::Uuid,
    pub relative_path: String,
    pub byte_len: usize,
    pub sha256: String,
    pub binding: PlannerReferenceBinding,
}

/// Explicitly select one existing text import by its exact stored relative path.
/// The expected store revision fences concurrent selection changes.
pub fn select(
    store: &PlanningStore,
    relative_path: &str,
    binding: PlannerReferenceBinding,
    expected_revision: &str,
) -> Result<SelectedReferenceSnapshot, String> {
    select_with_revision(store, relative_path, binding, expected_revision)
        .map(|(snapshot, _)| snapshot)
}

pub fn select_with_revision(
    store: &PlanningStore,
    relative_path: &str,
    binding: PlannerReferenceBinding,
    expected_revision: &str,
) -> Result<(SelectedReferenceSnapshot, String), String> {
    ensure_supported_platform()?;
    if binding.project_id != store.project_id || !valid_binding(&binding) {
        return Err("Planner reference binding is invalid or belongs to another project".into());
    }
    validate_import_path(relative_path)?;
    let bytes = read_bounded_import(store, relative_path)?;
    let snapshot = snapshot(relative_path, &bytes, binding, None)?;
    let encoded =
        serde_json::to_vec(&snapshot).map_err(|_| "Selection could not be encoded".to_owned())?;
    let (_, revision) = store
        .transaction_with_revision(
            &[(record_path(&snapshot.binding), encoded)],
            Some(expected_revision),
        )
        .map_err(|_| "Selection changed concurrently or could not be saved".to_owned())?;
    Ok((snapshot, revision))
}

/// Revalidate durable selection, exact content, and current immutable Planner binding.
pub fn load_current(
    store: &PlanningStore,
    current: &PlannerReferenceBinding,
) -> Result<SelectedReferenceSnapshot, String> {
    ensure_supported_platform()?;
    let (snapshot, _) = load_current_bytes(store, current)?;
    Ok(snapshot)
}

fn load_current_bytes(
    store: &PlanningStore,
    current: &PlannerReferenceBinding,
) -> Result<(SelectedReferenceSnapshot, Vec<u8>), String> {
    if current.project_id != store.project_id || !valid_binding(current) {
        return Err("Planner reference binding is invalid or belongs to another project".into());
    }
    let record_path = record_path(current);
    match std::fs::symlink_metadata(store.root.join(&record_path)) {
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err("No selected Planner reference".into());
        }
        Err(_) => return Err("Selected Planner reference record is unavailable".into()),
    }
    let bytes = read_bounded_relative(store, &record_path, MAX_SELECTION_RECORD_BYTES)
        .map_err(|_| "Selected Planner reference record is unavailable".to_owned())?;
    let saved: SelectedReferenceSnapshot = serde_json::from_slice(&bytes)
        .map_err(|_| "Selected Planner reference record is corrupt".to_owned())?;
    if saved.schema_version != 1 || saved.binding != *current {
        return Err("Selected Planner reference is stale for the current task or revision".into());
    }
    // Validate the persisted path before opening it, so corrupt state cannot
    // turn the store reader into an ambient file read.
    validate_import_path(&saved.relative_path)?;
    let content = read_bounded_import(store, &saved.relative_path)?;
    let verified = snapshot(
        &saved.relative_path,
        &content,
        current.clone(),
        Some(saved.generation),
    )?;
    if saved != verified {
        return Err("Selected Planner reference content changed".into());
    }
    Ok((saved, content))
}

/// Validate the durable selection and retain its bytes for a single turn.
pub fn prepare_lease(
    store: &PlanningStore,
    current: &PlannerReferenceBinding,
) -> Result<Option<PlannerReferenceLease>, String> {
    ensure_supported_platform()?;
    if current.project_id != store.project_id || !valid_binding(current) {
        return Err("Planner reference binding is invalid or belongs to another project".into());
    }
    match std::fs::symlink_metadata(store.root.join(record_path(current))) {
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err("Selected Planner reference record is unavailable".into()),
    }
    let (snapshot, bytes) = load_current_bytes(store, current)?;
    let lease = PlannerReferenceLease {
        binding: current.clone(),
        generation: snapshot.generation,
        store: store.clone(),
        sha256: snapshot.sha256,
        bytes: Arc::from(bytes),
    };
    Ok(Some(lease))
}

/// Validate the exact private selection record while holding the same
/// cross-process lock used by selection writes.
pub(super) fn with_current_generation<T>(
    store: &PlanningStore,
    binding: &PlannerReferenceBinding,
    generation: uuid::Uuid,
    read: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    ensure_supported_platform()?;
    let guarded = store.with_consistent_read_timeout(std::time::Duration::from_millis(250), || {
        Ok::<_, crate::artifacts::planning_store::StoreError>((|| {
            match std::fs::symlink_metadata(store.root.join(record_path(binding))) {
                Ok(_) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    return Err("Selected Planner reference lease is stale".into());
                }
                Err(_) => return Err("Selected Planner reference record is unavailable".into()),
            }
            let bytes =
                read_bounded_relative(store, &record_path(binding), MAX_SELECTION_RECORD_BYTES)?;
            let saved: SelectedReferenceSnapshot = serde_json::from_slice(&bytes)
                .map_err(|_| "Selected Planner reference record is corrupt".to_owned())?;
            if saved.schema_version != 1
                || saved.binding != *binding
                || saved.generation != generation
            {
                return Err("Selected Planner reference lease is stale".into());
            }
            read()
        })())
    });
    guarded.map_err(|_| "Selected Planner reference record is unavailable".to_owned())?
}

/// Remove only the binding; the imported document remains available for reselection.
pub fn clear(
    store: &PlanningStore,
    binding: &PlannerReferenceBinding,
    expected_revision: &str,
) -> Result<(), String> {
    clear_with_revision(store, binding, expected_revision).map(|_| ())
}

pub fn clear_with_revision(
    store: &PlanningStore,
    binding: &PlannerReferenceBinding,
    expected_revision: &str,
) -> Result<String, String> {
    ensure_supported_platform()?;
    if binding.project_id != store.project_id || !valid_binding(binding) {
        return Err("Planner reference binding is invalid or belongs to another project".into());
    }
    store
        .transaction_with_removals_and_revision(
            &[],
            &[record_path(binding)],
            Some(expected_revision),
        )
        .map(|(_, revision)| revision)
        .map_err(|_| "Selection changed concurrently or could not be cleared".into())
}

fn record_path(binding: &PlannerReferenceBinding) -> String {
    let identity = serde_json::to_vec(&(binding.project_id, &binding.task_id, &binding.feature_id))
        .expect("serializing a UUID and strings cannot fail");
    format!(
        "{RECORDS}/{}.json",
        Sha256::digest(&identity)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    )
}

/// Check whether a selection exists for this task and feature without needing
/// a readiness card. A present but malformed record is left for
/// `prepare_lease` to reject closed.
pub fn has_selection(
    store: &PlanningStore,
    project_id: uuid::Uuid,
    task_id: &str,
    feature_id: &str,
) -> Result<bool, String> {
    if project_id != store.project_id || task_id.is_empty() || feature_id.is_empty() {
        return Err("Planner reference lookup identity is invalid".into());
    }
    let key = PlannerReferenceBinding {
        project_id,
        workspace_id: "lookup-only".into(),
        task_id: task_id.into(),
        feature_uid: "lookup-only".into(),
        feature_id: feature_id.into(),
        spec_revision: "lookup-only".into(),
        plan_revision: None,
    };
    match std::fs::symlink_metadata(store.root.join(record_path(&key))) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(_) => Err("Selected Planner reference record is unavailable".into()),
    }
}

/// Check for any durable selection belonging to a feature when its canonical
/// plan card cannot provide the task identity for a lookup.
pub fn has_selection_for_feature(
    store: &PlanningStore,
    feature_uid: &str,
    feature_id: &str,
) -> Result<bool, String> {
    if feature_uid.trim().is_empty()
        || feature_uid.len() > 256
        || feature_id.trim().is_empty()
        || feature_id.len() > 256
    {
        return Err("Planner reference lookup identity is invalid".into());
    }
    let directory = store
        .resolve(std::path::Path::new(RECORDS))
        .map_err(|_| "Selected Planner reference state is unavailable".to_owned())?;
    let entries = match std::fs::read_dir(&directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(_) => return Err("Selected Planner reference state is unavailable".into()),
    };
    let mut scanned = 0;
    for entry in entries {
        let entry =
            entry.map_err(|_| "Selected Planner reference state is unavailable".to_owned())?;
        scanned += 1;
        if scanned > MAX_SELECTION_DIRECTORY_ENTRIES {
            return Err("Selected Planner reference state is unavailable".into());
        }
        if !entry.file_name().to_string_lossy().ends_with(".json") {
            continue;
        }
        let bytes = read_bounded_relative(
            store,
            &format!("{RECORDS}/{}", entry.file_name().to_string_lossy()),
            MAX_SELECTION_RECORD_BYTES,
        )
        .map_err(|_| "Selected Planner reference state is unavailable".to_owned())?;
        let selection = serde_json::from_slice::<SelectedReferenceSnapshot>(&bytes)
            .map_err(|_| "Selected Planner reference state is unavailable".to_owned())?;
        if selection.binding.feature_uid == feature_uid
            && selection.binding.feature_id == feature_id
        {
            return Ok(true);
        }
    }
    Ok(false)
}

pub fn supported_platform() -> bool {
    supported_platform_for(std::env::consts::OS, std::env::consts::ARCH)
}

fn supported_platform_for(os: &str, arch: &str) -> bool {
    os == "linux" && matches!(arch, "x86_64" | "aarch64")
}

fn ensure_supported_platform() -> Result<(), String> {
    if supported_platform() {
        Ok(())
    } else {
        Err("Private Planner references are supported only on Linux hosts with a supported local runtime".into())
    }
}

#[cfg(test)]
mod tests;
