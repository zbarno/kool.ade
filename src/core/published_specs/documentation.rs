use super::{
    MAX_DOCUMENT_BYTES, MAX_DOCUMENT_SET_BYTES, MAX_DOCUMENTS, PublishedDocument, PublishedSpecPin,
    PublishedSpecReader, git,
};
use sha2::{Digest, Sha256};

const MAX_TREE_LISTING_BYTES: usize = 2 * 1024 * 1024;

struct TreeEntry {
    mode: String,
    kind: String,
    object_id: String,
    path: String,
}

pub(super) fn read(
    reader: &PublishedSpecReader,
    pin: &PublishedSpecPin,
    spawned: &mut dyn FnMut(),
) -> anyhow::Result<Vec<PublishedDocument>> {
    reader.validate_pin_counted(pin, spawned)?;
    let listing = git::git_bytes_bounded_counted(
        &reader.repository_root,
        &[
            "ls-tree",
            "-rz",
            "-r",
            &pin.commit_sha,
            "--",
            "docs/koolade",
        ],
        MAX_TREE_LISTING_BYTES,
        spawned,
    )?;
    let entries = parse_listing(&listing)?;
    anyhow::ensure!(
        entries.len() <= MAX_DOCUMENTS,
        "published documentation contains too many files"
    );

    let mut selected = Vec::new();
    let mut total = 0usize;
    for entry in entries {
        if !is_selected(&entry.path) {
            continue;
        }
        super::validate_document_path(&entry.path)?;
        anyhow::ensure!(
            matches!(entry.mode.as_str(), "100644" | "100755") && entry.kind == "blob",
            "published document is not a regular file"
        );
        anyhow::ensure!(
            git::valid_object_id(&entry.object_id),
            "Git tree has an invalid object ID"
        );
        selected.push((entry.path, entry.object_id));
    }

    let objects = selected
        .iter()
        .map(|(_, oid)| oid.as_str())
        .collect::<Vec<_>>();
    let contents = git::cat_file_batch(
        &reader.repository_root,
        &objects,
        MAX_DOCUMENT_BYTES,
        MAX_DOCUMENT_SET_BYTES,
        spawned,
    )?;
    let mut documents = Vec::with_capacity(selected.len());
    for ((path, _), bytes) in selected.into_iter().zip(contents) {
        total = total.saturating_add(bytes.len());
        anyhow::ensure!(
            total <= MAX_DOCUMENT_SET_BYTES,
            "published documentation exceeds the aggregate size limit"
        );
        let content = String::from_utf8(bytes)
            .map_err(|_| anyhow::anyhow!("published document is not valid UTF-8"))?;
        let content_sha256 = format!("{:x}", Sha256::digest(content.as_bytes()));
        documents.push(PublishedDocument {
            pin: pin.clone(),
            path,
            content_sha256,
            content,
        });
    }
    Ok(documents)
}

fn is_selected(path: &str) -> bool {
    [
        "docs/koolade/product/",
        "docs/koolade/features/",
        "docs/koolade/architecture/",
    ]
    .iter()
    .any(|root| path.starts_with(root))
        && path.ends_with(".md")
        && !path.ends_with("/AGENTS.md")
}

fn parse_listing(listing: &[u8]) -> anyhow::Result<Vec<TreeEntry>> {
    if listing.is_empty() {
        return Ok(Vec::new());
    }
    anyhow::ensure!(
        listing.last() == Some(&0),
        "Git returned a malformed tree listing"
    );
    let mut entries = Vec::new();
    for record in listing[..listing.len() - 1].split(|byte| *byte == 0) {
        anyhow::ensure!(
            entries.len() < MAX_DOCUMENTS,
            "published documentation contains too many files"
        );
        let tab = record
            .iter()
            .position(|byte| *byte == b'\t')
            .ok_or_else(|| anyhow::anyhow!("Git returned a malformed tree entry"))?;
        let metadata = std::str::from_utf8(&record[..tab])?;
        let path = std::str::from_utf8(&record[tab + 1..])?.to_owned();
        let fields = metadata.split_ascii_whitespace().collect::<Vec<_>>();
        anyhow::ensure!(
            fields.len() == 3 && !path.is_empty(),
            "Git returned a malformed tree entry"
        );
        anyhow::ensure!(
            git::valid_object_id(fields[2]),
            "Git tree has an invalid object ID"
        );
        entries.push(TreeEntry {
            mode: fields[0].to_owned(),
            kind: fields[1].to_owned(),
            object_id: fields[2].to_owned(),
            path,
        });
    }
    Ok(entries)
}

#[cfg(test)]
pub(super) fn read_counted(
    reader: &PublishedSpecReader,
    pin: &PublishedSpecPin,
    launches: &mut usize,
) -> anyhow::Result<Vec<PublishedDocument>> {
    read(reader, pin, &mut || *launches += 1)
}
