use super::*;
pub(super) fn approved_feature(
    project: &Project,
    feature_id: &str,
) -> anyhow::Result<Option<(String, String, crate::core::lifecycle::PlanSnapshotV1)>> {
    let Some((_, markdown)) = project
        .state
        .active_features
        .iter()
        .find(|(id, _)| id == feature_id)
    else {
        return Ok(None);
    };
    let identity = crate::domain::ArtifactIdentity::from_markdown(markdown)
        .map_err(anyhow::Error::msg)?
        .ok_or_else(|| anyhow::anyhow!("feature identity is missing"))?;
    let snapshot = reviewed_snapshot(project, feature_id, &identity.uid, markdown)?;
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
    Ok(Some((markdown.clone(), identity.uid, snapshot)))
}

pub(super) fn validate_original(
    project: &Project,
    receipt: &FeaturePublicationReceipt,
    uid: &str,
    snapshot: &str,
    pin: &crate::core::published_specs::PublishedSpecPin,
    markdown: &str,
) -> anyhow::Result<PublishedSpecReader> {
    anyhow::ensure!(
        receipt.schema_version == 3
            && receipt.feature_uid == uid
            && receipt.snapshot_sha256 == snapshot,
        "supplemental consent applies only to the exact v3 publication receipt"
    );
    anyhow::ensure!(
        receipt.base_commit == pin.commit_sha
            && receipt.repository_id == pin.repository_id
            && receipt.published_ref == pin.reference,
        "original receipt is not bound to the current approved baseline"
    );
    anyhow::ensure!(
        matches!(receipt.head_commit.len(), 40 | 64)
            && receipt
                .head_commit
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit()),
        "original receipt head commit is invalid"
    );
    let repo = crate::core::spec_publication::trusted_github_repository(&project.state.repo_root)?;
    anyhow::ensure!(
        repo == receipt.target_repository,
        "original receipt target repository changed"
    );
    crate::core::spec_publication::validate_pull_request_url(
        &repo,
        &receipt.pull_request_url,
        "original publication receipt",
    )?;
    let reader = PublishedSpecReader::new(
        &project.state.repo_root,
        pin.repository_id.clone(),
        pin.reference.clone(),
    )?;
    reader.ensure_local_ref_unchanged(pin)?;
    let baseline_index = reader
        .read_optional(pin, INDEX)?
        .map_or_else(|| "# Navigation\n".to_owned(), |doc| doc.content);
    let baseline_root = reader
        .read_optional(pin, ROOT_INDEX)?
        .map_or_else(|| "# Navigation\n".to_owned(), |doc| doc.content);
    let legacy_index = legacy_append(&baseline_index, uid)?;
    let expected = [document_path(uid), INDEX.into(), ROOT_INDEX.into()];
    anyhow::ensure!(
        receipt.document_sha256.len() == 3
            && receipt
                .document_sha256
                .keys()
                .map(String::as_str)
                .collect::<std::collections::BTreeSet<_>>()
                == expected
                    .iter()
                    .map(String::as_str)
                    .collect::<std::collections::BTreeSet<_>>(),
        "original receipt does not bind exactly the legacy document set"
    );
    anyhow::ensure!(
        receipt.document_paths == expected,
        "original receipt document paths do not match the legacy publication set"
    );
    let mut original_docs = Vec::new();
    for (path, content) in [
        (document_path(uid), markdown.to_owned()),
        (INDEX.to_owned(), legacy_index),
        (ROOT_INDEX.to_owned(), baseline_root),
    ] {
        anyhow::ensure!(
            receipt.document_sha256.get(&path) == Some(&sha256(&content)),
            "original receipt does not prove the exact legacy document bytes"
        );
        original_docs.push(crate::core::spec_publication::DocumentationChange { path, content });
    }
    let consent = crate::core::spec_publication::PublicationConsent::confirmed(&original_docs)?;
    anyhow::ensure!(
        receipt.consent_sha256 == consent.digest(),
        "original receipt consent hash does not match legacy documents"
    );
    let mut branch_hash = sha2::Sha256::new();
    use sha2::Digest;
    branch_hash.update(receipt.base_commit.as_bytes());
    branch_hash.update(consent.digest().as_bytes());
    let branch = format!(
        "docs/koolade-spec-{}",
        &format!("{:x}", branch_hash.finalize())[..16]
    );
    anyhow::ensure!(
        receipt.branch == branch,
        "original receipt branch does not match its exact consent"
    );
    Ok(reader)
}

pub(super) fn legacy_append(index: &str, uid: &str) -> anyhow::Result<String> {
    crate::core::published_specs::append_legacy_feature_link(index, uid)
}

pub(super) fn sha256_bytes(bytes: &[u8]) -> String {
    use sha2::Digest;
    format!("{:x}", sha2::Sha256::digest(bytes))
}
