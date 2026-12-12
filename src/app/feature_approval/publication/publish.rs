use super::*;
use crate::{app::session::Project, core::published_specs::PublishedSpecReader};

/// Publish only the exact feature snapshot approved by independent review.
pub(crate) fn publish_reviewed(
    project: &mut Project,
    feature_id: &str,
    feature_uid: &str,
    snapshot_hash: &str,
    markdown: &str,
) -> anyhow::Result<String> {
    publish_using(
        project,
        feature_id,
        feature_uid,
        snapshot_hash,
        markdown,
        |root, repository_id, pin, changes, consent| {
            crate::core::spec_publication::publish_approved(
                root,
                repository_id,
                pin,
                changes,
                consent,
            )
        },
    )
}

#[cfg(not(test))]
pub(crate) use publish_reviewed as publish;

/// Unit tests model the protected merge by staging the same consented document
/// set and validating it through the fixture merge path. The resulting pin is
/// refreshed from the fixture's code Git repository before callers can proceed.
#[cfg(test)]
pub(crate) fn publish(
    project: &mut Project,
    feature_id: &str,
    feature_uid: &str,
    snapshot_hash: &str,
    markdown: &str,
) -> anyhow::Result<String> {
    super::stage::stage(project, feature_id, feature_uid, snapshot_hash, markdown)?;
    super::simulate::simulate_merged_feature(project, feature_uid, snapshot_hash)?;
    Ok("https://example.invalid/pull/1".into())
}

#[cfg_attr(test, allow(dead_code))]
fn publish_using(
    project: &mut Project,
    feature_id: &str,
    feature_uid: &str,
    snapshot_hash: &str,
    markdown: &str,
    publisher: impl FnOnce(
        &std::path::Path,
        &str,
        &crate::core::published_specs::PublishedSpecPin,
        &[crate::core::spec_publication::DocumentationChange],
        &crate::core::spec_publication::PublicationConsent,
    ) -> anyhow::Result<crate::core::spec_publication::PullRequest>,
) -> anyhow::Result<String> {
    let _lock = super::lock::FeaturePublicationLock::acquire(
        &project.state.planning_store.root,
        feature_uid,
    )?;
    validate_identity(feature_uid, snapshot_hash)?;
    let (receipt_path, pending_path) = paths(feature_uid, snapshot_hash);
    match project.state.planning_store.read(&receipt_path) {
        Ok(bytes) => {
            let receipt: FeaturePublicationReceipt = serde_json::from_slice(&bytes)?;
            anyhow::ensure!(
                matches!(receipt.schema_version, 1..=3),
                "unsupported feature publication receipt"
            );
            return Ok(receipt.pull_request_url);
        }
        Err(crate::artifacts::planning_store::StoreError::Io { source, .. })
            if source.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    let pending: PendingFeaturePublication =
        serde_json::from_slice(&project.state.planning_store.read(&pending_path)?)?;
    let pin = project
        .state
        .published_spec_pin
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("No published-spec baseline is pinned"))?;
    anyhow::ensure!(
        pending.published_pin == *pin,
        "published-spec pin changed after feature publication consent; review the new baseline"
    );
    let reader = PublishedSpecReader::new(
        &project.state.repo_root,
        pending.published_pin.repository_id.clone(),
        pending.published_pin.reference.clone(),
    )?;
    reader.ensure_local_ref_unchanged(&pending.published_pin)?;
    validate_pending_changes(
        &pending,
        feature_id,
        feature_uid,
        snapshot_hash,
        markdown,
        &reader,
        pin,
    )?;
    let snapshot = reviewed_snapshot(project, feature_id, feature_uid, markdown)?;
    anyhow::ensure!(
        snapshot.content_hash == snapshot_hash,
        "current feature no longer matches the reviewed snapshot"
    );
    anyhow::ensure!(
        crate::core::lifecycle::plan_snapshot::has_current_user_confirmation(
            &project.state.planning_store,
            &snapshot
        )? && crate::core::lifecycle::plan_snapshot::has_approved_review(
            &project.state.planning_store,
            &snapshot
        )?,
        "current feature snapshot is no longer confirmed and independently approved"
    );
    let pr = validate_document_set(
        &project.state.repo_root,
        &pending.published_pin.repository_id,
        &pending.published_pin,
        &pending.changes,
        publisher,
    )?;
    crate::core::spec_publication::validate_pull_request_url(
        &pr.target_repository,
        &pr.url,
        "publication receipt",
    )?;
    let receipt = FeaturePublicationReceipt {
        schema_version: 3,
        pull_request_url: pr.url.clone(),
        branch: pr.branch,
        base_commit: pr.base_commit,
        head_commit: pr.head_commit,
        feature_uid: pending.feature_uid.clone(),
        snapshot_sha256: pending.feature_snapshot_sha256.clone(),
        consent_sha256: pending.consent_sha256.clone(),
        document_paths: pending
            .changes
            .iter()
            .map(|change| change.path.clone())
            .collect(),
        document_sha256: pending
            .changes
            .iter()
            .map(|change| (change.path.clone(), super::sha256(&change.content)))
            .collect(),
        repository_id: pending.published_pin.repository_id.clone(),
        published_ref: pending.published_pin.reference.clone(),
        target_repository: pr.target_repository,
    };
    project
        .state
        .planning_store
        .atomic_write(&receipt_path, &serde_json::to_vec_pretty(&receipt)?)?;
    project.state.planning_store.remove(&pending_path)?;
    Ok(pr.url)
}

#[cfg(test)]
pub(crate) fn publish_with_test_injection(
    project: &mut Project,
    feature_id: &str,
    feature_uid: &str,
    snapshot_hash: &str,
    markdown: &str,
    publisher: impl FnOnce(
        &std::path::Path,
        &str,
        &crate::core::published_specs::PublishedSpecPin,
        &[crate::core::spec_publication::DocumentationChange],
        &crate::core::spec_publication::PublicationConsent,
    ) -> anyhow::Result<crate::core::spec_publication::PullRequest>,
) -> anyhow::Result<String> {
    publish_using(
        project,
        feature_id,
        feature_uid,
        snapshot_hash,
        markdown,
        publisher,
    )
}

#[cfg(test)]
pub(crate) fn publish_document_set_with_test_injection(
    repository_root: &std::path::Path,
    repository_id: &str,
    pin: &crate::core::published_specs::PublishedSpecPin,
    changes: &[crate::core::spec_publication::DocumentationChange],
    publisher: impl FnOnce(
        &std::path::Path,
        &str,
        &crate::core::published_specs::PublishedSpecPin,
        &[crate::core::spec_publication::DocumentationChange],
        &crate::core::spec_publication::PublicationConsent,
    ) -> anyhow::Result<crate::core::spec_publication::PullRequest>,
) -> anyhow::Result<crate::core::spec_publication::PullRequest> {
    validate_document_set(repository_root, repository_id, pin, changes, publisher)
}

pub(in crate::app::root::feature_approval) fn validate_document_set(
    repository_root: &std::path::Path,
    repository_id: &str,
    pin: &crate::core::published_specs::PublishedSpecPin,
    changes: &[crate::core::spec_publication::DocumentationChange],
    publisher: impl FnOnce(
        &std::path::Path,
        &str,
        &crate::core::published_specs::PublishedSpecPin,
        &[crate::core::spec_publication::DocumentationChange],
        &crate::core::spec_publication::PublicationConsent,
    ) -> anyhow::Result<crate::core::spec_publication::PullRequest>,
) -> anyhow::Result<crate::core::spec_publication::PullRequest> {
    crate::core::spec_publication::validate_changes(changes)?;
    let consent = crate::core::spec_publication::PublicationConsent::confirmed(changes)?;
    publisher(repository_root, repository_id, pin, changes, &consent)
}
