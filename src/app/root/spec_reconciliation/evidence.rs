use crate::harness::prompt_catalog::{EvidenceConfidentiality, EvidenceItem, EvidenceOrigin};
use sha2::{Digest as _, Sha256};

const MAX_ITEM_BYTES: usize = 16 * 1024;
const CHUNK_BYTES: usize = 15 * 1024;
const MAX_TOTAL_BYTES: usize = 384 * 1024;

/// Preserve complete source evidence while keeping each application evidence
/// item below its independent prompt bound. IDs bind every chunk to one source.
pub(in crate::app::root) fn evidence_items(
    id: &str,
    workspace_uid: &str,
    source: &str,
    content: &str,
) -> Result<Vec<EvidenceItem>, String> {
    if id.len() > 80 || id.trim().is_empty() {
        return Err("SpecReconciler evidence identity exceeds its supported bound".into());
    }
    if content.len() > MAX_TOTAL_BYTES {
        return Err(format!(
            "{source} evidence exceeds the SpecReconciler prompt limit"
        ));
    }
    if content.len() <= MAX_ITEM_BYTES {
        return Ok(vec![EvidenceItem {
            id: id.to_owned(),
            workspace_uid: workspace_uid.to_owned(),
            origin: EvidenceOrigin::Application,
            confidentiality: EvidenceConfidentiality::WorkspacePrivate,
            source: source.to_owned(),
            content: content.to_owned(),
        }]);
    }
    let chunks = utf8_chunks(content, CHUNK_BYTES);
    let digest = format!("{:x}", Sha256::digest(content.as_bytes()));
    let count = chunks.len();
    chunks
        .into_iter()
        .enumerate()
        .map(|(index, chunk)| {
            let chunk_id = if index == 0 {
                id.to_owned()
            } else {
                format!("{id}:chunk-{index:04}-of-{count:04}")
            };
            let chunk_content = format!(
                "source_id={id}\nchunk={}/{count}\nsha256={digest}\n{}",
                index + 1,
                chunk
            );
            if chunk_id.len() > 128 || chunk_content.len() > MAX_ITEM_BYTES {
                return Err(format!("{source} evidence chunk exceeds its prompt limit"));
            }
            Ok(EvidenceItem {
                id: chunk_id,
                workspace_uid: workspace_uid.to_owned(),
                origin: EvidenceOrigin::Application,
                confidentiality: EvidenceConfidentiality::WorkspacePrivate,
                source: source.to_owned(),
                content: chunk_content,
            })
        })
        .collect()
}

fn utf8_chunks(content: &str, max_bytes: usize) -> Vec<&str> {
    if content.is_empty() {
        return vec![content];
    }
    let mut chunks = Vec::new();
    let mut start = 0;
    while start < content.len() {
        let mut end = (start + max_bytes).min(content.len());
        while !content.is_char_boundary(end) {
            end -= 1;
        }
        chunks.push(&content[start..end]);
        start = end;
    }
    chunks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunks_are_bounded_utf8_safe_and_linked_to_complete_source() {
        let content = "α🧪z".repeat(12_000);
        let items =
            evidence_items("plan:synthetic", "workspace", "approved-plan", &content).unwrap();

        assert!(items.len() > 1);
        assert!(
            items
                .iter()
                .all(|item| item.content.len() <= MAX_ITEM_BYTES)
        );
        assert!(
            items
                .iter()
                .all(|item| item.content.starts_with("source_id=plan:synthetic\nchunk="))
        );
        let recovered = items
            .iter()
            .map(|item| {
                item.content
                    .split_once("\n")
                    .unwrap()
                    .1
                    .split_once("\n")
                    .unwrap()
                    .1
                    .split_once("\n")
                    .unwrap()
                    .1
            })
            .fold(String::new(), |mut recovered, chunk| {
                recovered.push_str(chunk);
                recovered
            });
        assert_eq!(recovered, content);
        assert_eq!(items[0].id, "plan:synthetic");
        assert!(items[1].id.starts_with("plan:synthetic:chunk-"));
    }

    #[test]
    fn short_evidence_preserves_its_id_and_text() {
        let items =
            evidence_items("plan:synthetic", "workspace", "approved-plan", "small").unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id, "plan:synthetic");
        assert_eq!(items[0].content, "small");
    }

    #[test]
    fn oversized_source_is_rejected_before_chunking() {
        let error = evidence_items(
            "plan:synthetic",
            "workspace",
            "approved-plan",
            &"x".repeat(MAX_TOTAL_BYTES + 1),
        )
        .unwrap_err();
        assert_eq!(
            error,
            "approved-plan evidence exceeds the SpecReconciler prompt limit"
        );
    }
}
