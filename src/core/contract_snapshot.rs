//! Immutable inputs for one feature task batch. The planning root owns this
//! snapshot; checkout paths are deliberately excluded from the committed file.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use crate::artifacts::planning_store::PlanningRoot;
use crate::core::state::PlannerState;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BatchContract {
    pub feature_id: String,
    pub feature_specification: String,
    pub product_modules: BTreeMap<String, String>,
    pub repository_bases: BTreeMap<String, String>,
    pub configuration: String,
}

pub fn batch_contract_matches_feature<R: PlanningRoot + ?Sized>(
    repo: &R,
    directory: &str,
    feature_id: &str,
    feature: &str,
) -> bool {
    let store_task_root = format!("{}/", crate::artifacts::planning_store::paths::TASKS);
    let Some(name) = directory.strip_prefix(&store_task_root) else {
        return false;
    };
    if name.is_empty() || name.contains('/') || name.contains('\\') {
        return false;
    }
    let layout = repo.planning_layout();
    let Some(batch_dir) = layout.task_batch(name) else {
        return false;
    };
    let Ok(dir_meta) = std::fs::symlink_metadata(&batch_dir) else {
        return false;
    };
    if !dir_meta.is_dir() || dir_meta.file_type().is_symlink() {
        return false;
    }
    let path = batch_dir.join("contract.json");
    let Ok(file_meta) = std::fs::symlink_metadata(&path) else {
        return false;
    };
    if !file_meta.is_file() || file_meta.file_type().is_symlink() {
        return false;
    }
    repo.read_planning_path(&path)
        .ok()
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .and_then(|text| serde_json::from_str::<BatchContract>(&text).ok())
        .is_some_and(|snapshot| {
            snapshot.feature_id == feature_id
                && crate::core::workflow::feature_contract(&snapshot.feature_specification)
                    == crate::core::workflow::feature_contract(feature)
        })
}

fn references_module(feature: &str, id: &str, path: &str, title: &str) -> bool {
    feature.contains(path)
        || feature.contains(&format!("product:{id}"))
        || feature.contains(title)
        || id
            .split_once('-')
            .and_then(|(number, _)| number.parse::<u32>().ok())
            .is_some_and(|number| mentions_module_number(feature, number))
}

fn mentions_module_number(text: &str, number: u32) -> bool {
    let normalized = text.to_ascii_lowercase();
    [format!("module {number:02}"), format!("module {number}")]
        .iter()
        .any(|label| {
            normalized.match_indices(label).any(|(start, _)| {
                let before = normalized[..start].chars().next_back();
                let end = start + label.len();
                let after = normalized[end..].chars().next();
                before.is_none_or(|ch| !ch.is_ascii_alphanumeric())
                    && after.is_none_or(|ch| !ch.is_ascii_digit())
            })
        })
}

pub fn freeze(state: &PlannerState) -> anyhow::Result<Option<BatchContract>> {
    let Some((feature_id, feature)) = &state.active_feature else {
        return Ok(None);
    };
    anyhow::ensure!(
        crate::core::project_repos::ProjectManifest::load(&state.planning_store)?
            == state.repositories,
        "Project repository manifest changed during generation"
    );
    let config = String::from_utf8(
        state
            .planning_store
            .read(crate::artifacts::planning_store::paths::PROJECT_CONFIG)?,
    )?;
    anyhow::ensure!(
        crate::artifacts::config_io::parse(&config).map_err(anyhow::Error::msg)? == state.config,
        "Planning configuration changed during generation"
    );
    let mut product_modules = BTreeMap::new();
    let modules = crate::artifacts::product_docs::load_documents(&state.planning_store)?
        .ok_or_else(|| anyhow::anyhow!("Product modules are missing"))?;
    for document in modules {
        if references_module(
            feature,
            &document.module.id,
            &document.module.path,
            &document.module.title,
        ) {
            product_modules.insert(document.module.id, document.content);
        }
    }
    anyhow::ensure!(
        !product_modules.is_empty(),
        "Feature {feature_id} does not identify affected product modules"
    );
    let repository_bases = repository_bases(state, feature)?;
    Ok(Some(BatchContract {
        feature_id: feature_id.clone(),
        feature_specification: feature.clone(),
        product_modules,
        repository_bases,
        configuration: crate::artifacts::config_io::serialize(&state.config),
    }))
}

fn repository_bases(
    state: &PlannerState,
    feature: &str,
) -> anyhow::Result<BTreeMap<String, String>> {
    if let Some(identity) = crate::domain::ArtifactIdentity::from_markdown(feature)?
        && let Some(task) = crate::core::lifecycle::plan_snapshot::workflow_task_intent(
            &state.planning_store,
            &identity.uid,
        )
        .map_err(anyhow::Error::msg)?
    {
        let work = crate::core::planning_work::load_one(&state.planning_store, task)?;
        let binding = work
            .planning_workflow
            .ok_or_else(|| anyhow::anyhow!("missing workflow assignment"))?;
        let intent = work
            .git_intents
            .get("root")
            .ok_or_else(|| anyhow::anyhow!("missing approved root Git intent"))?;
        intent.validate()?;
        anyhow::ensure!(
            work.feature_uid.as_ref() == Some(&identity.uid)
                && binding.git_intent_revision.as_ref() == Some(&intent.approval_revision),
            "workflow repository assignment changed"
        );
        return Ok(BTreeMap::from([(
            intent.repository_id.clone(),
            intent.source_sha.clone(),
        )]));
    }
    let mut repository_bases = BTreeMap::new();
    for repository in &state.repositories.repositories {
        let checkout =
            state
                .repositories
                .target(&state.planning_store, &state.repo_root, &repository.id)?;
        let output = std::process::Command::new("git")
            .args(["rev-parse", "HEAD"])
            .current_dir(checkout)
            .output()?;
        anyhow::ensure!(
            output.status.success(),
            "Cannot read base revision for {}",
            repository.id
        );
        repository_bases.insert(
            repository.id.clone(),
            String::from_utf8(output.stdout)?.trim().to_string(),
        );
    }
    Ok(repository_bases)
}

#[cfg(test)]
mod tests;
