//! Explicitly renew feature publication consent against a refreshed baseline.
use super::*;
use crate::{app::session::Project, core::published_specs::PublishedSpecReader};

#[path = "renewal/prepare.rs"]
mod prepare;

pub(crate) fn preview(
    project: &Project,
    feature_id: &str,
) -> anyhow::Result<crate::ui::FeaturePublicationRenewal> {
    if let Some(preview) = super::supplemental::preview(project, feature_id)? {
        return Ok(preview);
    }
    let store = &project.state.planning_store;
    let store_revision = store.revision()?;
    let (pending, pin, uid, _) = renewal_inputs(project, feature_id)?;
    let reader = PublishedSpecReader::new(
        &project.state.repo_root,
        pin.repository_id.clone(),
        pin.reference.clone(),
    )?;
    reader.ensure_local_ref_unchanged(&pin)?;
    let (_, markdown) = project
        .state
        .active_features
        .iter()
        .find(|(id, _)| id == feature_id)
        .ok_or_else(|| anyhow::anyhow!("active feature is unavailable"))?;
    let proposed_changes = prepare::changes(&reader, &pin, &uid, markdown)?;
    let proposed_digest =
        crate::core::spec_publication::PublicationConsent::confirmed(&proposed_changes)?
            .digest()
            .to_owned();
    let (_, pending_path) = paths(&uid, &pending.feature_snapshot_sha256);
    let pending_bytes = store.read(&pending_path)?;
    let pending_at_revision: PendingFeaturePublication = serde_json::from_slice(&pending_bytes)?;
    ensure_same_pending(&pending, &pending_at_revision)?;
    anyhow::ensure!(
        store.revision()? == store_revision,
        "publication state changed while preparing the consent documents"
    );
    Ok(crate::ui::FeaturePublicationRenewal {
        feature_id: pending.feature_id,
        feature_uid: uid,
        snapshot_sha256: pending.feature_snapshot_sha256,
        baseline: pin,
        prior_pending_sha256: sha256_bytes(&pending_bytes),
        store_revision,
        proposed_digest,
        proposed_changes,
        supplemental_receipt_sha256: None,
        supplemental_pull_request_url: None,
    })
}

pub(crate) fn renew(
    project: &mut Project,
    authorization: &crate::ui::FeaturePublicationRenewal,
) -> anyhow::Result<()> {
    if authorization.supplemental_receipt_sha256.is_some() {
        return super::supplemental::renew(project, authorization);
    }
    let feature_id = authorization.feature_id.as_str();
    let _lock = super::lock::FeaturePublicationLock::acquire(
        &project.state.planning_store.root,
        &authorization.feature_uid,
    )?;
    let (mut pending, pin, uid, markdown) = renewal_inputs(project, feature_id)?;
    anyhow::ensure!(
        pin == authorization.baseline
            && uid == authorization.feature_uid
            && pending.feature_snapshot_sha256 == authorization.snapshot_sha256,
        "feature or published baseline changed; refresh the consent card"
    );
    let store = &project.state.planning_store;
    let (_, pending_path) = paths(&uid, &pending.feature_snapshot_sha256);
    anyhow::ensure!(
        store.revision()? == authorization.store_revision,
        "private publication state changed; refresh the consent card"
    );
    let bytes = store.read(&pending_path)?;
    anyhow::ensure!(
        sha256_bytes(&bytes) == authorization.prior_pending_sha256,
        "pending publication changed; refresh the consent card"
    );
    let saved: PendingFeaturePublication = serde_json::from_slice(&bytes)?;
    ensure_same_pending(&pending, &saved)?;
    let reader = PublishedSpecReader::new(
        &project.state.repo_root,
        pin.repository_id.clone(),
        pin.reference.clone(),
    )?;
    reader.ensure_local_ref_unchanged(&pin)?;
    reader.ensure_descendant(&pending.published_pin, &pin)?;
    let old_reader = PublishedSpecReader::new(
        &project.state.repo_root,
        pending.published_pin.repository_id.clone(),
        pending.published_pin.reference.clone(),
    )?;
    let old_feature = old_reader.read_optional(&pending.published_pin, &document_path(&uid))?;
    let new_feature = reader.read_optional(&pin, &document_path(&uid))?;
    anyhow::ensure!(
        old_feature
            .as_ref()
            .map(|document| &document.content_sha256)
            == new_feature
                .as_ref()
                .map(|document| &document.content_sha256),
        "feature path changed since the previous publication consent"
    );
    validate_pending_changes(
        &pending,
        feature_id,
        &uid,
        &pending.feature_snapshot_sha256,
        &markdown,
        &old_reader,
        &pending.published_pin,
    )?;
    let prepared = prepare::changes(&reader, &pin, &uid, &markdown)?;
    let consent = crate::core::spec_publication::PublicationConsent::confirmed(&prepared)?;
    anyhow::ensure!(
        prepared == authorization.proposed_changes
            && consent.digest() == authorization.proposed_digest,
        "prepared publication documents changed; review the exact documents again"
    );
    crate::core::spec_publication::ensure_no_prior_publication_branch(
        &project.state.repo_root,
        &pending.published_pin,
        &pending.consent_sha256,
    )?;
    pending.changes = prepared;
    pending.published_pin = pin;
    pending.consent_sha256 = consent.digest().to_owned();
    store.transaction_with_revision(
        &[(pending_path, serde_json::to_vec_pretty(&pending)?)],
        Some(&authorization.store_revision),
    )?;
    Ok(())
}

fn sha256_bytes(bytes: &[u8]) -> String {
    use sha2::Digest;
    format!("{:x}", sha2::Sha256::digest(bytes))
}

fn ensure_same_pending(
    expected: &PendingFeaturePublication,
    actual: &PendingFeaturePublication,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        serde_json::to_vec(expected)? == serde_json::to_vec(actual)?,
        "pending publication changed; refresh the consent card"
    );
    Ok(())
}

fn renewal_inputs(
    project: &Project,
    feature_id: &str,
) -> anyhow::Result<(
    PendingFeaturePublication,
    crate::core::published_specs::PublishedSpecPin,
    String,
    String,
)> {
    let markdown = project
        .state
        .active_features
        .iter()
        .find(|(id, _)| id == feature_id)
        .map(|(_, body)| body.clone())
        .ok_or_else(|| anyhow::anyhow!("active feature is unavailable"))?;
    let identity = crate::domain::ArtifactIdentity::from_markdown(&markdown)
        .map_err(anyhow::Error::msg)?
        .ok_or_else(|| anyhow::anyhow!("feature identity is missing"))?;
    let snapshot = reviewed_snapshot(project, feature_id, &identity.uid, &markdown)?;
    anyhow::ensure!(
        crate::core::lifecycle::plan_snapshot::has_current_user_confirmation(
            &project.state.planning_store,
            &snapshot
        )? && crate::core::lifecycle::plan_snapshot::has_approved_review(
            &project.state.planning_store,
            &snapshot
        )?,
        "current feature snapshot is not both confirmed and independently approved"
    );
    let (receipt_path, pending_path) = paths(&identity.uid, &snapshot.content_hash);
    match project.state.planning_store.read(&receipt_path) {
        Ok(_) => anyhow::bail!("publication receipt already exists; renewal is not safe"),
        Err(crate::artifacts::planning_store::StoreError::Io { source, .. })
            if source.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    let pending: PendingFeaturePublication =
        serde_json::from_slice(&project.state.planning_store.read(&pending_path)?)?;
    let old_reader = PublishedSpecReader::new(
        &project.state.repo_root,
        pending.published_pin.repository_id.clone(),
        pending.published_pin.reference.clone(),
    )?;
    validate_pending_changes(
        &pending,
        feature_id,
        &identity.uid,
        &snapshot.content_hash,
        &markdown,
        &old_reader,
        &pending.published_pin,
    )?;
    let pin = project
        .state
        .published_spec_pin
        .clone()
        .ok_or_else(|| anyhow::anyhow!("no refreshed published baseline is pinned"))?;
    anyhow::ensure!(
        !super::pin_is_published(project, &identity.uid, &markdown),
        "the feature is already published at the refreshed baseline"
    );
    anyhow::ensure!(
        pending.published_pin != pin,
        "publication consent already matches the current baseline"
    );
    anyhow::ensure!(
        pin.repository_id == pending.published_pin.repository_id
            && pin.reference == pending.published_pin.reference,
        "published repository or ref changed since consent"
    );
    Ok((pending, pin, identity.uid, markdown))
}
