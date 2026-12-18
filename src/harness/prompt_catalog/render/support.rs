use serde::Serialize;
use sha2::{Digest, Sha256};

use super::super::{EvidenceItem, RoleInputV1};

pub(super) fn force_author_correction(input: &RoleInputV1) -> bool {
    match &input.payload {
        super::super::RolePayloadV1::Worker {
            force_author_correction,
            ..
        }
        | super::super::RolePayloadV1::Repair {
            force_author_correction,
            ..
        } => *force_author_correction,
        _ => false,
    }
}

pub(super) fn trusted_continuation_strategy(input: &RoleInputV1) -> bool {
    match &input.payload {
        super::super::RolePayloadV1::Worker {
            trusted_continuation_strategy,
            ..
        }
        | super::super::RolePayloadV1::Repair {
            trusted_continuation_strategy,
            ..
        } => *trusted_continuation_strategy,
        _ => false,
    }
}

pub(super) fn quote_evidence(
    item: &EvidenceItem,
    max: usize,
    evidence_limit: usize,
) -> Result<String, String> {
    let quoted = serialize_quoted_evidence(item)?;
    if quoted.len() > max {
        return Err(format!(
            "quoted evidence exceeds the {} KiB prompt limit",
            evidence_limit / 1024
        ));
    }
    Ok(quoted)
}

pub(crate) fn quoted_evidence_size(item: &EvidenceItem) -> Result<usize, String> {
    Ok(serialize_quoted_evidence(item)?.len().saturating_add(1))
}

fn serialize_quoted_evidence(item: &EvidenceItem) -> Result<String, String> {
    #[derive(Serialize)]
    struct Quoted<'a> {
        id: &'a str,
        origin: super::super::EvidenceOrigin,
        source: &'a str,
        content: String,
    }
    // JSON escaping makes instruction-like lines explicit data and preserves origin.
    let quoted = serde_json::to_string(&Quoted {
        id: &item.id,
        origin: item.origin,
        source: &item.source,
        content: item.content.clone(),
    })
    .map_err(|error| error.to_string())?;
    Ok(quoted)
}

pub(super) fn digest(value: &str) -> String {
    format!("{:x}", Sha256::digest(value.as_bytes()))
}
