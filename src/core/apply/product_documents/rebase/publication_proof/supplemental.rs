use crate::core::published_specs::{PublishedSpecPin, PublishedSpecReader};
use sha2::Digest;

pub(super) struct SupplementalProof<'a> {
    pub identity: &'a crate::domain::ArtifactIdentity,
    pub snapshot: &'a str,
    pub markdown: &'a str,
    pub original_bytes: &'a [u8],
    pub target_repository: &'a str,
    pub pull_request_url: &'a str,
}

pub(super) fn supplemental_proves_exact_set(
    store: &crate::artifacts::planning_store::PlanningStore,
    reader: &PublishedSpecReader,
    base: &PublishedSpecPin,
    current: &PublishedSpecPin,
    proof: SupplementalProof<'_>,
) -> anyhow::Result<bool> {
    let SupplementalProof {
        identity,
        snapshot,
        markdown,
        original_bytes,
        target_repository,
        pull_request_url,
    } = proof;
    let supplemental_path = format!(
        "state/feature_publications/supplemental/{}-{}.json",
        identity.uid, snapshot
    );
    let supplemental_bytes = match store.read(&supplemental_path) {
        Ok(bytes) => bytes,
        Err(crate::artifacts::planning_store::StoreError::Io { source, .. })
            if source.kind() == std::io::ErrorKind::NotFound =>
        {
            return Ok(false);
        }
        Err(error) => return Err(error.into()),
    };
    let supplemental: serde_json::Value = serde_json::from_slice(&supplemental_bytes)?;
    let Some(value) = supplemental.as_object() else {
        return Ok(false);
    };
    let original: serde_json::Value = serde_json::from_slice(original_bytes)?;
    anyhow::ensure!(
        store.published_repository_root.is_some(),
        "published repository is unavailable"
    );
    let original_hash = format!("{:x}", sha2::Sha256::digest(original_bytes));
    let valid_scope = value.len() == 10
        && value
            .get("schema_version")
            .and_then(serde_json::Value::as_u64)
            == Some(1)
        && value.get("feature_uid").and_then(serde_json::Value::as_str)
            == Some(identity.uid.as_str())
        && value
            .get("snapshot_sha256")
            .and_then(serde_json::Value::as_str)
            == Some(snapshot)
        && value
            .get("original_receipt_sha256")
            .and_then(serde_json::Value::as_str)
            == Some(original_hash.as_str())
        && value
            .get("pull_request_url")
            .and_then(serde_json::Value::as_str)
            == Some(pull_request_url)
        && value
            .get("target_repository")
            .and_then(serde_json::Value::as_str)
            == Some(target_repository)
        && value.get("branch").and_then(serde_json::Value::as_str)
            == original.get("branch").and_then(serde_json::Value::as_str)
        && value
            .get("baseline")
            .and_then(|v| v.get("commit_sha"))
            .and_then(serde_json::Value::as_str)
            == Some(base.commit_sha.as_str())
        && value
            .get("baseline")
            .and_then(|v| v.get("repository_id"))
            .and_then(serde_json::Value::as_str)
            == Some(base.repository_id.as_str())
        && value
            .get("baseline")
            .and_then(|v| v.get("reference"))
            .and_then(serde_json::Value::as_str)
            == Some(base.reference.as_str())
        && base.repository_id == current.repository_id
        && base.reference == current.reference;
    if !valid_scope {
        return Ok(false);
    }
    reader.ensure_local_ref_unchanged(current)?;
    reader.ensure_descendant(base, current)?;
    let baseline_index = reader
        .read_optional(base, "docs/koolade/features/AGENTS.md")?
        .map_or_else(|| "# Navigation\n".to_owned(), |doc| doc.content);
    let baseline_root = reader
        .read_optional(base, "docs/koolade/AGENTS.md")?
        .map_or_else(|| "# Navigation\n".to_owned(), |doc| doc.content);
    let legacy_index =
        crate::core::published_specs::append_legacy_feature_link(&baseline_index, &identity.uid)?;
    let feature_path = crate::core::published_specs::feature_document_path(&identity.uid);
    let original_docs = [
        (feature_path.clone(), markdown.to_owned()),
        ("docs/koolade/features/AGENTS.md".to_owned(), legacy_index),
        ("docs/koolade/AGENTS.md".to_owned(), baseline_root),
    ];
    let original_hashes = original
        .get("document_sha256")
        .and_then(serde_json::Value::as_object);
    let Some(original_hashes) = original_hashes else {
        return Ok(false);
    };
    if original_docs.iter().any(|(path, content)| {
        original_hashes
            .get(path)
            .and_then(serde_json::Value::as_str)
            != Some(format!("{:x}", sha2::Sha256::digest(content.as_bytes())).as_str())
    }) {
        return Ok(false);
    }
    let expected_original_paths = [
        crate::core::published_specs::feature_document_path(&identity.uid),
        "docs/koolade/features/AGENTS.md".to_owned(),
        "docs/koolade/AGENTS.md".to_owned(),
    ];
    if original_hashes.len() != expected_original_paths.len()
        || expected_original_paths
            .iter()
            .any(|path| !original_hashes.contains_key(path))
    {
        return Ok(false);
    }
    let original_changes = original_docs
        .iter()
        .map(
            |(path, content)| crate::core::spec_publication::DocumentationChange {
                path: path.clone(),
                content: content.clone(),
            },
        )
        .collect::<Vec<_>>();
    let original_consent =
        crate::core::spec_publication::PublicationConsent::confirmed(&original_changes)?;
    if original
        .get("consent_sha256")
        .and_then(serde_json::Value::as_str)
        != Some(original_consent.digest())
    {
        return Ok(false);
    }
    let mut branch_hash = sha2::Sha256::new();
    branch_hash.update(base.commit_sha.as_bytes());
    branch_hash.update(original_consent.digest().as_bytes());
    let branch_id = format!("{:x}", branch_hash.finalize());
    if original.get("branch").and_then(serde_json::Value::as_str)
        != Some(format!("docs/koolade-spec-{}", &branch_id[..16]).as_str())
    {
        return Ok(false);
    }
    let original_paths_match = original
        .get("document_paths")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|paths| {
            paths
                .iter()
                .map(serde_json::Value::as_str)
                .collect::<Option<Vec<_>>>()
                .is_some_and(|paths| {
                    paths
                        == expected_original_paths
                            .iter()
                            .map(String::as_str)
                            .collect::<Vec<_>>()
                })
        });
    if original
        .get("base_commit")
        .and_then(serde_json::Value::as_str)
        != Some(base.commit_sha.as_str())
        || original
            .get("repository_id")
            .and_then(serde_json::Value::as_str)
            != Some(base.repository_id.as_str())
        || original
            .get("published_ref")
            .and_then(serde_json::Value::as_str)
            != Some(base.reference.as_str())
        || original
            .get("feature_uid")
            .and_then(serde_json::Value::as_str)
            != Some(identity.uid.as_str())
        || original
            .get("snapshot_sha256")
            .and_then(serde_json::Value::as_str)
            != Some(snapshot)
        || !original_paths_match
    {
        return Ok(false);
    }
    let index = reader
        .read_optional(base, "docs/koolade/features/AGENTS.md")?
        .map_or_else(|| "# Navigation\n".to_owned(), |doc| doc.content);
    let corrected_index =
        crate::core::published_specs::add_sorted_feature_link(&index, &identity.uid)?;
    let expected = [
        (feature_path, markdown.to_owned()),
        (
            "docs/koolade/features/AGENTS.md".to_owned(),
            corrected_index,
        ),
        (
            "docs/koolade/AGENTS.md".to_owned(),
            reader
                .read_optional(base, "docs/koolade/AGENTS.md")?
                .map_or_else(|| "# Navigation\n".to_owned(), |doc| doc.content),
        ),
    ];
    let Some(document_hashes) = value
        .get("document_sha256")
        .and_then(serde_json::Value::as_object)
    else {
        return Ok(false);
    };
    if document_hashes.len() != expected.len()
        || expected
            .iter()
            .any(|(path, _)| !document_hashes.contains_key(path))
    {
        return Ok(false);
    }
    let mut changes = Vec::new();
    for (path, _) in &expected {
        let Some(hash) = document_hashes
            .get(path)
            .and_then(serde_json::Value::as_str)
        else {
            return Ok(false);
        };
        let Some(document) = reader.read_optional(current, path)? else {
            return Ok(false);
        };
        if format!("{:x}", sha2::Sha256::digest(document.content.as_bytes())) != hash
            || expected
                .iter()
                .find(|(expected_path, _)| expected_path == path)
                .is_none_or(|(_, content)| content != &document.content)
        {
            return Ok(false);
        }
        changes.push(crate::core::spec_publication::DocumentationChange {
            path: path.clone(),
            content: document.content,
        });
    }
    let consent = crate::core::spec_publication::PublicationConsent::confirmed(&changes)?;
    Ok(value
        .get("consent_sha256")
        .and_then(serde_json::Value::as_str)
        == Some(consent.digest()))
}
