//! Rebase private proposals only when their published document families are unchanged.
use super::*;
use crate::core::{published_specs::PublishedSpecReader, state::PlannerState};
use std::collections::BTreeMap;

#[path = "rebase/publication_proof.rs"]
mod publication_proof;

pub(super) fn recover_current(state: &PlannerState, uid: &str) -> anyhow::Result<bool> {
    let store = &state.planning_store;
    let Some(draft) = load_current(store)? else {
        return Ok(false);
    };
    if draft.base_published_spec_pin == store.published_spec_pin {
        return Ok(false);
    }
    let contains = draft.changes.iter().any(|change| {
        change.document_id.starts_with("feature:")
            && crate::domain::ArtifactIdentity::from_markdown(&change.content)
                .ok()
                .flatten()
                .is_some_and(|identity| identity.uid == uid)
    });
    if !contains {
        return Ok(false);
    }
    let base = draft
        .base_published_spec_pin
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("The private draft has no verifiable published base"))?;
    let current = store
        .published_spec_pin
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("The current published revision is unavailable"))?;
    anyhow::ensure!(
        base.repository_id == current.repository_id && base.reference == current.reference,
        "Private draft reconciliation requires the original repository and published ref"
    );
    let repository = store.published_repository_root.as_ref().ok_or_else(|| {
        anyhow::anyhow!("Private draft reconciliation requires its code repository")
    })?;
    let reader = PublishedSpecReader::for_primary_repository(repository)?;
    let before = reader.read_documentation(base)?;
    let after = reader.read_documentation(current)?;
    reader.ensure_descendant(base, current)?;
    let product_changed = draft
        .changes
        .iter()
        .any(|change| change.document_id.starts_with("product:"));
    let before = before
        .into_iter()
        .map(|doc| (doc.path.clone(), doc))
        .collect::<BTreeMap<_, _>>();
    let after = after
        .into_iter()
        .map(|doc| (doc.path.clone(), doc))
        .collect::<BTreeMap<_, _>>();
    let mut published = Vec::new();
    for doc in after
        .values()
        .filter(|doc| doc.path.starts_with("docs/koolade/features/"))
    {
        if let Some(identity) = crate::domain::ArtifactIdentity::from_markdown(&doc.content)? {
            published.push((identity, doc.content.as_str()));
        }
    }
    if product_changed {
        let product_documents =
            |documents: &BTreeMap<String, crate::core::published_specs::PublishedDocument>| {
                documents
                    .iter()
                    .filter(|(path, _)| path.starts_with("docs/koolade/product/"))
                    .map(|(path, document)| (path.clone(), document.content_sha256.clone()))
                    .collect::<BTreeMap<_, _>>()
            };
        anyhow::ensure!(
            product_documents(&before) == product_documents(&after),
            "Published product documents changed; the private draft requires explicit reconciliation"
        );
    }
    for change in &draft.changes {
        if let Some(display_id) = change.document_id.strip_prefix("feature:") {
            let identity = crate::domain::ArtifactIdentity::from_markdown(&change.content)?
                .ok_or_else(|| {
                    anyhow::anyhow!("The private feature draft has no immutable identity")
                })?;
            anyhow::ensure!(
                identity.display_id == display_id,
                "Private feature identity does not match its document ID"
            );
            let path = crate::core::published_specs::feature_document_path(&identity.uid);
            if document_content(&before, &path) != document_content(&after, &path) {
                anyhow::ensure!(
                    document_content(&after, &path) == Some(change.content.as_str()),
                    "Published specification documents changed; the private draft requires explicit reconciliation"
                );
                anyhow::ensure!(
                    publication_proof::proves_exact_reviewed_publication(
                        store,
                        &reader,
                        base,
                        current,
                        &identity,
                        display_id,
                        &change.content
                    )?,
                    "Published specification documents changed; the private draft requires explicit reconciliation"
                );
            }
            if let Some(doc) = after.get(&path) {
                let metadata = crate::domain::ChangeMetadata::require_markdown(&doc.content)?;
                anyhow::ensure!(
                    !metadata.status.is_terminal(),
                    "Native reconciliation will not reopen a published terminal feature"
                );
            }
            let aliases = published
                .iter()
                .filter(|(owner, _)| {
                    owner.uid == identity.uid || owner.display_id == identity.display_id
                })
                .collect::<Vec<_>>();
            anyhow::ensure!(
                aliases.is_empty()
                    || aliases.len() == 1
                        && aliases[0].0.uid == identity.uid
                        && aliases[0].0.display_id == identity.display_id,
                "Private feature draft identity collides with a published owner; explicit reconciliation is required"
            );
        }
    }
    let cancelled = crate::persistence::cancelled_work::load(store)?;
    let mut identities = std::collections::BTreeSet::new();
    for change in &draft.changes {
        if !change.document_id.starts_with("feature:") {
            continue;
        }
        let metadata = crate::domain::ChangeMetadata::require_markdown(&change.content)?;
        let identity = crate::domain::ArtifactIdentity::from_markdown(&change.content)?
            .ok_or_else(|| {
                anyhow::anyhow!("The private feature draft has no immutable identity")
            })?;
        anyhow::ensure!(
            identity.uid == metadata.uid
                && identity.display_id == metadata.display_id
                && change.document_id == format!("feature:{}", identity.display_id)
                && identities.insert(identity.uid),
            "Private feature identities conflict; explicit reconciliation is required"
        );
        anyhow::ensure!(
            !metadata.status.is_terminal(),
            "Native reconciliation will not reopen a terminal draft"
        );
        anyhow::ensure!(
            !cancelled.contains(&crate::persistence::cancelled_work::planning_id(
                &metadata.uid
            )),
            "Native reconciliation will not restore cancelled work"
        );
    }
    let files = snapshot_files(store, draft.changes)?
        .into_iter()
        .map(|(path, text)| (path, text.into_bytes()))
        .collect::<Vec<_>>();
    reader.ensure_local_ref_unchanged(current)?;
    store.transaction(&files, Some(&state.baseline_planning_revision))?;
    Ok(true)
}

fn document_content<'a>(
    documents: &'a BTreeMap<String, crate::core::published_specs::PublishedDocument>,
    path: &str,
) -> Option<&'a str> {
    documents
        .get(path)
        .map(|document| document.content.as_str())
}

pub(crate) fn recover_stale_current(state: &PlannerState) -> anyhow::Result<bool> {
    let Some(draft) = load_current(&state.planning_store)? else {
        return Ok(false);
    };
    if draft.base_published_spec_pin == state.planning_store.published_spec_pin {
        return Ok(false);
    }
    for change in draft
        .changes
        .iter()
        .filter(|change| change.document_id.starts_with("feature:"))
    {
        if let Some(identity) = crate::domain::ArtifactIdentity::from_markdown(&change.content)? {
            return recover_current(state, &identity.uid);
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests;
