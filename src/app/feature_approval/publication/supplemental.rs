//! One-time reconsent for a v3 publication whose feature index used legacy append order.
use super::*;
use crate::{app::session::Project, core::published_specs::PublishedSpecReader};

const INDEX: &str = "docs/koolade/features/AGENTS.md";
const ROOT_INDEX: &str = "docs/koolade/AGENTS.md";

#[path = "supplemental/validation.rs"]
mod validation;
use validation::{approved_feature, sha256_bytes, validate_original};

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct SupplementalReceipt {
    schema_version: u32,
    feature_uid: String,
    snapshot_sha256: String,
    original_receipt_sha256: String,
    pull_request_url: String,
    branch: String,
    target_repository: String,
    baseline: crate::core::published_specs::PublishedSpecPin,
    consent_sha256: String,
    document_sha256: std::collections::BTreeMap<String, String>,
}

fn supplemental_path(uid: &str, snapshot: &str) -> String {
    format!("state/feature_publications/supplemental/{uid}-{snapshot}.json")
}

pub(super) fn preview(
    project: &Project,
    feature_id: &str,
) -> anyhow::Result<Option<crate::ui::FeaturePublicationRenewal>> {
    let Some((markdown, uid, snapshot)) = approved_feature(project, feature_id)? else {
        return Ok(None);
    };
    let store = &project.state.planning_store;
    let (receipt_path, _) = paths(&uid, &snapshot.content_hash);
    let original = match store.read(&receipt_path) {
        Ok(bytes) => bytes,
        Err(crate::artifacts::planning_store::StoreError::Io { source, .. })
            if source.kind() == std::io::ErrorKind::NotFound =>
        {
            return Ok(None);
        }
        Err(error) => return Err(error.into()),
    };
    let pin = project
        .state
        .published_spec_pin
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("no published baseline is pinned"))?;
    let supplemental = supplemental_path(&uid, &snapshot.content_hash);
    match store.read(&supplemental) {
        Ok(_) => anyhow::bail!("supplemental publication consent already exists"),
        Err(crate::artifacts::planning_store::StoreError::Io { source, .. })
            if source.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    let receipt: FeaturePublicationReceipt = serde_json::from_slice(&original)?;
    let reader = validate_original(
        project,
        &receipt,
        &uid,
        &snapshot.content_hash,
        pin,
        &markdown,
    )?;
    let baseline_index = reader
        .read_optional(pin, INDEX)?
        .map_or_else(|| "# Navigation\n".to_owned(), |doc| doc.content);
    let corrected = add_navigation_link(&baseline_index, &uid)?;
    anyhow::ensure!(
        corrected != baseline_index,
        "legacy navigation link is already present"
    );
    let baseline_root = reader
        .read_optional(pin, ROOT_INDEX)?
        .map_or_else(|| "# Navigation\n".to_owned(), |doc| doc.content);
    let changes = vec![
        crate::core::spec_publication::DocumentationChange {
            path: document_path(&uid),
            content: markdown,
        },
        crate::core::spec_publication::DocumentationChange {
            path: INDEX.into(),
            content: corrected,
        },
        crate::core::spec_publication::DocumentationChange {
            path: ROOT_INDEX.into(),
            content: baseline_root,
        },
    ];
    crate::core::spec_publication::validate_changes(&changes)?;
    let digest = crate::core::spec_publication::PublicationConsent::confirmed(&changes)?
        .digest()
        .to_owned();
    let revision = store.revision()?;
    Ok(Some(crate::ui::FeaturePublicationRenewal {
        feature_id: feature_id.to_owned(),
        feature_uid: uid,
        snapshot_sha256: snapshot.content_hash,
        baseline: pin.clone(),
        prior_pending_sha256: sha256_bytes(&original),
        store_revision: revision,
        proposed_digest: digest,
        proposed_changes: changes,
        supplemental_receipt_sha256: Some(sha256_bytes(&original)),
        supplemental_pull_request_url: Some(receipt.pull_request_url),
    }))
}

pub(super) fn renew(
    project: &mut Project,
    authorization: &crate::ui::FeaturePublicationRenewal,
) -> anyhow::Result<()> {
    let _lock = super::lock::FeaturePublicationLock::acquire(
        &project.state.planning_store.root,
        &authorization.feature_uid,
    )?;
    let (markdown, uid, snapshot) = approved_feature(project, &authorization.feature_id)?
        .ok_or_else(|| anyhow::anyhow!("feature is no longer current"))?;
    anyhow::ensure!(
        uid == authorization.feature_uid && snapshot.content_hash == authorization.snapshot_sha256,
        "feature snapshot changed; refresh the consent preview"
    );
    let store = &project.state.planning_store;
    anyhow::ensure!(
        store.revision()? == authorization.store_revision,
        "private publication state changed; refresh the consent preview"
    );
    let (receipt_path, _) = paths(&uid, &snapshot.content_hash);
    let original = store.read(&receipt_path)?;
    let original_hash = sha256_bytes(&original);
    anyhow::ensure!(
        authorization.supplemental_receipt_sha256.as_deref() == Some(original_hash.as_str()),
        "original publication receipt changed"
    );
    let pin = project
        .state
        .published_spec_pin
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("no published baseline is pinned"))?;
    anyhow::ensure!(
        pin == &authorization.baseline,
        "published baseline changed; refresh the consent preview"
    );
    let receipt: FeaturePublicationReceipt = serde_json::from_slice(&original)?;
    anyhow::ensure!(
        authorization.supplemental_pull_request_url.as_deref()
            == Some(receipt.pull_request_url.as_str()),
        "original publication URL changed"
    );
    let reader = validate_original(
        project,
        &receipt,
        &uid,
        &snapshot.content_hash,
        pin,
        &markdown,
    )?;
    let baseline_index = reader
        .read_optional(pin, INDEX)?
        .map_or_else(|| "# Navigation\n".to_owned(), |doc| doc.content);
    let baseline_root = reader
        .read_optional(pin, ROOT_INDEX)?
        .map_or_else(|| "# Navigation\n".to_owned(), |doc| doc.content);
    let prepared = vec![
        crate::core::spec_publication::DocumentationChange {
            path: document_path(&uid),
            content: markdown,
        },
        crate::core::spec_publication::DocumentationChange {
            path: INDEX.into(),
            content: add_navigation_link(&baseline_index, &uid)?,
        },
        crate::core::spec_publication::DocumentationChange {
            path: ROOT_INDEX.into(),
            content: baseline_root,
        },
    ];
    let consent = crate::core::spec_publication::PublicationConsent::confirmed(&prepared)?;
    anyhow::ensure!(
        prepared == authorization.proposed_changes
            && consent.digest() == authorization.proposed_digest,
        "corrected document set changed; review the exact documents again"
    );
    let path = supplemental_path(&uid, &snapshot.content_hash);
    match store.read(&path) {
        Ok(_) => anyhow::bail!("supplemental publication consent already exists"),
        Err(crate::artifacts::planning_store::StoreError::Io { source, .. })
            if source.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    let supplemental = SupplementalReceipt {
        schema_version: 1,
        feature_uid: uid.clone(),
        snapshot_sha256: snapshot.content_hash.clone(),
        original_receipt_sha256: original_hash,
        pull_request_url: receipt.pull_request_url,
        branch: receipt.branch,
        target_repository: receipt.target_repository,
        baseline: pin.clone(),
        consent_sha256: consent.digest().to_owned(),
        document_sha256: prepared
            .iter()
            .map(|doc| (doc.path.clone(), sha256(&doc.content)))
            .collect(),
    };
    store.transaction_with_revision(
        &[(path, serde_json::to_vec_pretty(&supplemental)?)],
        Some(&authorization.store_revision),
    )?;
    Ok(())
}
