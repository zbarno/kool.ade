use super::*;
use crate::artifacts::planning_store::{PlanningRoot, PlanningStore};
mod dependencies;
#[cfg(test)]
pub(super) use dependencies::reviewed_sibling_binding;
pub use dependencies::{completed_dependency_context, completed_dependency_context_with_store};
mod repository_id;
pub(crate) use repository_id::task_repository_id_with_store;

#[cfg(test)]
pub(super) fn read_ticket(repo: &Path, ticket: &str) -> anyhow::Result<String> {
    read_ticket_and_identity(repo, ticket).map(|(text, _, _)| text)
}

pub(super) fn ticket_identity<R: PlanningRoot + ?Sized>(
    repo: &R,
    ticket: &str,
) -> anyhow::Result<Option<String>> {
    read_ticket_and_identity(repo, ticket).map(|(_, identity, _)| identity)
}

pub(super) fn read_ticket_and_identity<R: PlanningRoot + ?Sized>(
    repo: &R,
    ticket: &str,
) -> anyhow::Result<(
    String,
    Option<String>,
    Option<crate::artifacts::task_docs::TaskMetadata>,
)> {
    anyhow::ensure!(
        (crate::artifacts::layout::ArtifactLayout::is_task_ticket_path(ticket)
            || ticket.starts_with(&format!(
                "{}/",
                crate::artifacts::planning_store::paths::TASKS
            )))
            && Path::new(ticket)
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(crate::artifacts::task_docs::is_task_story_filename),
        "Select a generated task story (numbered or feature-ID filename)"
    );
    anyhow::ensure!(
        Path::new(ticket)
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_))),
        "Invalid ticket path"
    );
    let path = repo
        .planning_layout()
        .canonical_path(ticket)
        .ok_or_else(|| anyhow::anyhow!("Invalid ticket path"))?;
    let raw = String::from_utf8(repo.read_planning_path(&path)?)?;
    let artifact_identity = crate::domain::ArtifactIdentity::from_markdown(&raw)?;
    let identity = artifact_identity.as_ref().map(|id| id.uid.clone());
    let metadata = crate::artifacts::task_docs::parse_metadata(&raw)?;
    if let Some(metadata) = &metadata {
        anyhow::ensure!(
            artifact_identity.is_some(),
            "Task metadata has no Kool.ad/e artifact identity"
        );
        metadata.validate(artifact_identity.as_ref())?;
    }
    let text = crate::artifacts::task_docs::visible_content(&raw);
    anyhow::ensure!(!text.trim().is_empty(), "Ticket is empty");
    Ok((text, identity, metadata))
}

pub fn target_repository(planning_root: &Path, ticket: &str) -> anyhow::Result<PathBuf> {
    let store = PlanningStore::new(
        uuid::Uuid::nil(),
        planning_root,
        crate::artifacts::planning_store::StoreMode::ManagedLocal,
    );
    target_repository_with_store(&store, planning_root, ticket)
}

pub fn target_repository_with_store(
    planning_store: &PlanningStore,
    code_root: &Path,
    ticket: &str,
) -> anyhow::Result<PathBuf> {
    let manifest = crate::core::project_repos::ProjectManifest::load(planning_store)?;
    let id = task_repository_id_with_store(planning_store, ticket)?;
    manifest.target(planning_store, code_root, &id)
}

pub(crate) fn task_repository_id(
    metadata: Option<&crate::artifacts::task_docs::TaskMetadata>,
) -> anyhow::Result<String> {
    metadata
        .map(|metadata| metadata.repository_id.clone())
        .ok_or_else(|| anyhow::anyhow!("Task story has no current repository metadata"))
}

#[cfg(test)]
pub(super) fn scoped_product_context(
    planning_root: &Path,
    ticket: &str,
) -> anyhow::Result<Option<String>> {
    let store = PlanningStore::new(
        uuid::Uuid::nil(),
        planning_root,
        crate::artifacts::planning_store::StoreMode::ManagedLocal,
    );
    scoped_product_context_with_store(&store, ticket)
}

pub(crate) fn scoped_product_context_with_store(
    planning_store: &PlanningStore,
    ticket: &str,
) -> anyhow::Result<Option<String>> {
    let Some(parent) = Path::new(ticket).parent() else {
        return Ok(None);
    };
    let relative = parent.join("contract.json").to_string_lossy().into_owned();
    let bytes = match planning_store.read(&relative) {
        Ok(bytes) => bytes,
        Err(crate::artifacts::planning_store::StoreError::Io { source, .. })
            if source.kind() == std::io::ErrorKind::NotFound =>
        {
            return Ok(None);
        }
        Err(error) => return Err(error.into()),
    };
    let contract: crate::core::contract_snapshot::BatchContract = serde_json::from_slice(&bytes)?;
    let mut context = String::new();
    for (id, body) in contract.product_modules {
        context.push_str(&format!("\n=== product:{id} ===\n{body}\n"));
    }
    Ok(Some(context))
}

pub(super) fn title(ticket: &str) -> String {
    ticket
        .lines()
        .next()
        .unwrap_or("Implement ticket")
        .trim_start_matches('#')
        .trim()
        .chars()
        .take(200)
        .collect()
}
pub(super) fn specification_matches_task(ticket: &str, specification: &str) -> bool {
    let feature = ticket
        .lines()
        .find_map(|line| line.strip_prefix("Feature: "));
    let title = specification
        .lines()
        .find_map(|line| line.strip_prefix("# "));
    match (feature, title) {
        (Some(feature), Some(title)) => title
            .to_ascii_lowercase()
            .contains(&feature.to_ascii_lowercase()),
        _ => true,
    }
}

/// Recognize the deliberately narrow contract used by audit/demonstration
/// tickets. Requiring all three independent statements prevents an ordinary
/// implementation task from turning a no-op report into a successful result.
pub(crate) fn permits_evidence_only_completion(ticket: &str) -> bool {
    let contract = ticket.to_ascii_lowercase();
    [
        "this ticket lands zero planner code",
        "explicitly unchanged",
        "no product-repo file may be created or modified by this ticket",
    ]
    .iter()
    .all(|statement| contract.contains(statement))
        || ([
            "pure verification",
            "commits no bytes",
            "this ticket itself changed no repository file",
        ]
        .iter()
        .all(|statement| contract.contains(statement)))
}
