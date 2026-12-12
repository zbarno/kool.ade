use crate::core::published_specs::{PublishedSpecPin, PublishedSpecReader};
use sha2::Digest;

#[path = "publication_proof/supplemental.rs"]
mod supplemental;
use supplemental::supplemental_proves_exact_set;

/// Permit the changed feature path only when its exact reviewed snapshot was
/// published through the local consent pipeline and the pinned tree contains
/// those exact bytes. The PR head need not be an ancestor: squash merges create
/// a different commit, so the bound base and exact path/content are the proof.
pub(super) fn proves_exact_reviewed_publication(
    store: &crate::artifacts::planning_store::PlanningStore,
    reader: &PublishedSpecReader,
    base: &PublishedSpecPin,
    current: &PublishedSpecPin,
    identity: &crate::domain::ArtifactIdentity,
    feature_id: &str,
    markdown: &str,
) -> anyhow::Result<bool> {
    let metadata = crate::domain::ChangeMetadata::require_markdown(markdown)?;
    anyhow::ensure!(
        !metadata.status.is_terminal(),
        "A terminal private feature cannot use publication refresh recovery"
    );
    let snapshot = crate::core::lifecycle::plan_snapshot::from_feature_with_author(
        store,
        feature_id,
        identity,
        markdown,
        &crate::core::workflow::feature_contract(markdown),
    )
    .map_err(anyhow::Error::msg)?;
    anyhow::ensure!(
        crate::core::lifecycle::plan_snapshot::has_current_user_confirmation(store, &snapshot)?
            && crate::core::lifecycle::plan_snapshot::has_approved_review(store, &snapshot)?,
        "Published feature refresh requires retained confirmation and independent review"
    );

    let receipt_path = format!(
        "state/feature_publications/{}-{}.json",
        identity.uid, snapshot.content_hash
    );
    let bytes = match store.read(&receipt_path) {
        Ok(bytes) => bytes,
        Err(crate::artifacts::planning_store::StoreError::Io { source, .. })
            if source.kind() == std::io::ErrorKind::NotFound =>
        {
            return Ok(false);
        }
        Err(error) => return Err(error.into()),
    };
    let receipt: serde_json::Value = serde_json::from_slice(&bytes)?;
    let Some(object) = receipt.as_object() else {
        return Ok(false);
    };
    let Some(target_repository) = object
        .get("target_repository")
        .and_then(serde_json::Value::as_str)
    else {
        return Ok(false);
    };
    let Some(pull_request_url) = object
        .get("pull_request_url")
        .and_then(serde_json::Value::as_str)
    else {
        return Ok(false);
    };
    let Some(repository_root) = store.published_repository_root.as_deref() else {
        return Ok(false);
    };
    let trusted_repository =
        crate::core::spec_publication::trusted_github_repository(repository_root)?;
    if target_repository != trusted_repository.as_str() {
        return Ok(false);
    }
    if crate::core::spec_publication::validate_pull_request_url(
        target_repository,
        pull_request_url,
        "stored publication receipt",
    )
    .is_err()
    {
        return Ok(false);
    }
    let feature_path = crate::core::published_specs::feature_document_path(&identity.uid);
    let expected_path_vector = [
        feature_path.clone(),
        "docs/koolade/features/AGENTS.md".to_owned(),
        "docs/koolade/AGENTS.md".to_owned(),
    ];
    let Some(paths) = object
        .get("document_paths")
        .and_then(serde_json::Value::as_array)
    else {
        return Ok(false);
    };
    let paths = paths
        .iter()
        .map(serde_json::Value::as_str)
        .collect::<Option<Vec<_>>>();
    let Some(paths) = paths else {
        return Ok(false);
    };
    let expected_paths = expected_path_vector
        .iter()
        .map(String::as_str)
        .collect::<std::collections::BTreeSet<_>>();
    let Some(document_hashes) = object
        .get("document_sha256")
        .and_then(serde_json::Value::as_object)
    else {
        return Ok(false);
    };
    let valid = object.len() == 13
        && object
            .get("schema_version")
            .and_then(serde_json::Value::as_u64)
            == Some(3)
        && object
            .get("feature_uid")
            .and_then(serde_json::Value::as_str)
            == Some(identity.uid.as_str())
        && object
            .get("snapshot_sha256")
            .and_then(serde_json::Value::as_str)
            == Some(snapshot.content_hash.as_str())
        && object
            .get("base_commit")
            .and_then(serde_json::Value::as_str)
            == Some(base.commit_sha.as_str())
        && object
            .get("repository_id")
            .and_then(serde_json::Value::as_str)
            == Some(base.repository_id.as_str())
        && object
            .get("published_ref")
            .and_then(serde_json::Value::as_str)
            == Some(base.reference.as_str())
        && base.repository_id == current.repository_id
        && base.reference == current.reference
        && object
            .get("head_commit")
            .and_then(serde_json::Value::as_str)
            .is_some_and(valid_object_id)
        && object
            .get("consent_sha256")
            .and_then(serde_json::Value::as_str)
            .is_some_and(valid_sha256)
        && object
            .get("branch")
            .and_then(serde_json::Value::as_str)
            .is_some()
        && paths.len() == expected_path_vector.len()
        && paths
            .iter()
            .copied()
            .eq(expected_path_vector.iter().map(String::as_str))
        && document_hashes.len() == 3
        && document_hashes
            .keys()
            .map(String::as_str)
            .collect::<std::collections::BTreeSet<_>>()
            == expected_paths;
    if !valid {
        return Ok(false);
    }
    let mut reviewed_documents = Vec::with_capacity(3);
    for path in &expected_paths {
        let Some(expected_hash) = document_hashes
            .get(*path)
            .and_then(serde_json::Value::as_str)
        else {
            return Ok(false);
        };
        let Some(document) = reader.read_optional(current, path)? else {
            return Ok(false);
        };
        if !valid_sha256(expected_hash)
            || format!("{:x}", sha2::Sha256::digest(document.content.as_bytes())) != expected_hash
        {
            return supplemental_proves_exact_set(
                store,
                reader,
                base,
                current,
                supplemental::SupplementalProof {
                    identity,
                    snapshot: &snapshot.content_hash,
                    markdown,
                    original_bytes: &bytes,
                    target_repository,
                    pull_request_url,
                },
            );
        }
        if *path == feature_path.as_str() && document.content.as_bytes() != markdown.as_bytes() {
            return supplemental_proves_exact_set(
                store,
                reader,
                base,
                current,
                supplemental::SupplementalProof {
                    identity,
                    snapshot: &snapshot.content_hash,
                    markdown,
                    original_bytes: &bytes,
                    target_repository,
                    pull_request_url,
                },
            );
        }
        reviewed_documents.push(crate::core::spec_publication::DocumentationChange {
            path: (*path).to_owned(),
            content: document.content,
        });
    }
    let consent =
        crate::core::spec_publication::PublicationConsent::confirmed(&reviewed_documents)?;
    let consent_digest = consent.digest();
    let mut branch_hash = sha2::Sha256::new();
    branch_hash.update(base.commit_sha.as_bytes());
    branch_hash.update(consent_digest.as_bytes());
    let branch_id = format!("{:x}", branch_hash.finalize());
    let expected_branch = format!("docs/koolade-spec-{}", &branch_id[..16]);
    Ok(object
        .get("consent_sha256")
        .and_then(serde_json::Value::as_str)
        == Some(consent_digest)
        && object.get("branch").and_then(serde_json::Value::as_str)
            == Some(expected_branch.as_str()))
}

fn valid_sha256(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn valid_object_id(value: &str) -> bool {
    matches!(value.len(), 40 | 64) && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}
