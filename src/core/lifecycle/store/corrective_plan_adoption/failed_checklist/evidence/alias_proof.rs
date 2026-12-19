use super::*;

pub(in crate::core::lifecycle::store::corrective_plan_adoption::failed_checklist) fn validate_alias_proof(
    alias_proofs: &[implementation::FailedChecklistAliasProof],
    failed_item_indexes: &[u8],
    prior_plan: &CorrectivePlanV1,
) -> Result<(), StoreError> {
    if prior_plan.failed_checklist.is_none() {
        if alias_proofs.is_empty() {
            return Ok(());
        }
        return Err(super::invalid("unexpected failed-checklist alias proof"));
    }
    let failed = failed_item_indexes
        .iter()
        .copied()
        .collect::<std::collections::BTreeSet<_>>();
    if failed.len() != failed_item_indexes.len()
        || failed.is_empty()
        || alias_proofs.is_empty()
        || alias_proofs.iter().any(|proof| {
            !failed.contains(&proof.item_index)
                || prior_plan
                    .items
                    .get(proof.item_index as usize)
                    .is_none_or(|item| item.item_uid != proof.item_uid)
                || !safe_rust_source_path(&proof.changed_path)
                || !valid_rust_test_name(&proof.test_name)
                || !valid_sha256(&proof.source_blob_sha256)
        })
    {
        return Err(super::invalid(
            "trusted direct-alias proof is missing or mismatched for failed checklist items",
        ));
    }
    let proof_indexes = alias_proofs
        .iter()
        .map(|proof| proof.item_index)
        .collect::<std::collections::BTreeSet<_>>();
    if proof_indexes.len() != alias_proofs.len() {
        return Err(super::invalid("failed-checklist alias proof is duplicated"));
    }
    Ok(())
}

fn safe_rust_source_path(path: &str) -> bool {
    path.starts_with("src/")
        && path.ends_with(".rs")
        && !path
            .chars()
            .any(|character| matches!(character, '\\' | ':' | '\0'))
        && path.split('/').all(|part| {
            !part.is_empty()
                && part != "."
                && part != ".."
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"_.-".contains(&byte))
        })
}

fn valid_rust_test_name(name: &str) -> bool {
    crate::core::implementation::repair_checklist::rust_identifier(name)
}

fn valid_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}
