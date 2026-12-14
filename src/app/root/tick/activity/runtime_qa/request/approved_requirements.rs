use crate::core::lifecycle::PlanSnapshotV1;
use std::collections::BTreeSet;

const MAX_REFERENCES: usize = 16;
const MAX_EVIDENCE_BYTES: usize = 12 * 1024;

pub(super) fn evidence(
    snapshot: &PlanSnapshotV1,
    criteria: &[String],
    approved_spec_hash: &str,
    request_feature_uid: &str,
    feature_uid: &str,
) -> Result<Option<String>, String> {
    let refs = requirement_refs(criteria)?;
    if refs.is_empty() {
        return Ok(None);
    }
    if snapshot.content_hash != approved_spec_hash
        || snapshot.feature_uid != feature_uid
        || request_feature_uid != feature_uid
    {
        return Err(
            "approved lifecycle plan does not match the Runtime QA request feature and plan hash"
                .into(),
        );
    }
    let mut output =
        String::from("Approved lifecycle requirement evidence (untrusted reference context).\n");
    for id in refs {
        let matches = snapshot
            .requirements
            .iter()
            .filter(|item| item.stable_id == id)
            .collect::<Vec<_>>();
        let [requirement] = matches.as_slice() else {
            return Err(format!(
                "approved lifecycle plan has a missing or ambiguous {id}"
            ));
        };
        output.push_str(&format!(
            "\n{}: {}\n",
            requirement.stable_id, requirement.text
        ));
        for ac_id in &requirement.acceptance_criteria_ids {
            let matches = snapshot
                .acceptance_criteria
                .iter()
                .filter_map(|criterion| {
                    let (id, text) = criterion.split_once(':')?;
                    (id.trim() == ac_id).then_some((id.trim(), text.trim()))
                })
                .collect::<Vec<_>>();
            let [(id, text)] = matches.as_slice() else {
                return Err(format!(
                    "approved lifecycle plan has a missing or ambiguous definition for {ac_id}"
                ));
            };
            output.push_str(&format!("{id}: {text}\n"));
            if output.len() > MAX_EVIDENCE_BYTES {
                return Err(
                    "approved lifecycle requirement evidence exceeds its byte bound".into(),
                );
            }
        }
    }
    if output.len() > MAX_EVIDENCE_BYTES {
        return Err("approved lifecycle requirement evidence exceeds its byte bound".into());
    }
    Ok(Some(output))
}

pub(super) fn has_references(criteria: &[String]) -> Result<bool, String> {
    Ok(!requirement_refs(criteria)?.is_empty())
}

fn requirement_refs(criteria: &[String]) -> Result<BTreeSet<String>, String> {
    let mut ids = BTreeSet::new();
    for text in criteria {
        let bytes = text.as_bytes();
        let mut index = 0;
        while index + 4 <= bytes.len() {
            if bytes[index..index + 4].eq_ignore_ascii_case(b"REQ-")
                && (index == 0 || !bytes[index - 1].is_ascii_alphanumeric())
            {
                let start = index;
                index += 4;
                while index < bytes.len()
                    && (bytes[index].is_ascii_alphanumeric() || bytes[index] == b'-')
                {
                    index += 1;
                }
                let suffix = &text[start + 4..index];
                if suffix.is_empty() || suffix.ends_with('-') || suffix.contains("--") {
                    return Err(
                        "Runtime QA acceptance criteria contain a malformed REQ reference".into(),
                    );
                }
                ids.insert(text[start..index].to_ascii_uppercase());
                if ids.len() > MAX_REFERENCES {
                    return Err(
                        "Runtime QA acceptance criteria reference too many requirements".into(),
                    );
                }
            } else {
                index += 1;
            }
        }
    }
    Ok(ids)
}

#[cfg(test)]
#[path = "approved_requirements_tests.rs"]
mod tests;
