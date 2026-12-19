pub(super) fn valid_binding(checklist: &crate::ui::task_detail::FailedChecklistView) -> bool {
    use std::collections::HashSet;

    let valid_sha = checklist.review_sha256.len() == 64
        && checklist
            .review_sha256
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit());
    if uuid::Uuid::parse_str(&checklist.prior_decision_uid).is_err()
        || !valid_sha
        || checklist.items.is_empty()
    {
        return false;
    }
    let mut item_ids = HashSet::new();
    let mut has_failed = false;
    let items_valid = checklist.items.iter().all(|item| {
        let mut item_findings = HashSet::new();
        let valid_item = !item.prior_item_uid.trim().is_empty()
            && uuid::Uuid::parse_str(&item.prior_item_uid).is_ok()
            && item_ids.insert(item.prior_item_uid.as_str())
            && !item.instruction.trim().is_empty()
            && item.finding_ids.iter().all(|finding| {
                !finding.trim().is_empty() && item_findings.insert(finding.as_str())
            });
        has_failed |= !item.finding_ids.is_empty();
        valid_item
    });
    let mut proof_indexes = HashSet::new();
    let proofs_valid = if checklist.evidence_correction {
        !checklist.alias_proofs.is_empty()
            && checklist.alias_proofs.iter().all(|proof| {
                let index = usize::from(proof.item_index);
                checklist.items.get(index).is_some_and(|item| {
                    item.prior_item_uid == proof.item_uid
                        && !item.finding_ids.is_empty()
                        && proof.changed_path.starts_with("src/")
                        && proof.changed_path.ends_with(".rs")
                        && crate::core::implementation::repair_checklist::rust_identifier(
                            &proof.test_name,
                        )
                        && proof.source_blob_sha256.len() == 64
                        && proof
                            .source_blob_sha256
                            .bytes()
                            .all(|byte| byte.is_ascii_hexdigit())
                        && proof_indexes.insert(index)
                })
            })
    } else {
        checklist.alias_proofs.is_empty()
    };
    items_valid && has_failed && proofs_valid
}

pub(super) fn build_revised_instructions(
    checklist: &crate::ui::task_detail::FailedChecklistView,
    additions: &[String],
) -> Result<Vec<String>, &'static str> {
    if !valid_binding(checklist) || additions.len() != checklist.items.len() {
        return Err("invalid failed-checklist binding");
    }
    if !checklist.items[0]
        .instruction
        .split_whitespace()
        .any(|token| token == "require-new-rust-tests")
    {
        return Err("the original first instruction must retain require-new-rust-tests");
    }
    let mut revised = Vec::with_capacity(checklist.items.len());
    let mut marker_text = String::from("require-new-rust-tests repair-checklist");
    for (index, (item, addition)) in checklist.items.iter().zip(additions).enumerate() {
        marker_text.push_str(&format!(" item-{}", index + 1));
        if item.finding_ids.is_empty() {
            revised.push(item.instruction.clone());
        } else {
            let addition = addition.trim();
            if addition.is_empty() {
                return Err("every failed item needs a resolution addition");
            }
            let tokens = addition.split_whitespace().collect::<Vec<_>>();
            let sources = tokens
                .iter()
                .filter_map(|token| token.strip_prefix("require-source-change"))
                .collect::<Vec<_>>();
            let tests = tokens
                .iter()
                .filter(|token| {
                    token.starts_with("require-new-rust-test")
                        && !token.starts_with("require-new-rust-tests")
                })
                .collect::<Vec<_>>();
            let source_path = sources.first().and_then(|source| source.strip_prefix('='));
            if sources.len() != 1 || tests.len() != 1 {
                return Err(
                    "each failed item needs exactly one valid source path and Rust test marker",
                );
            }
            if source_path
                .filter(|path| {
                    crate::core::implementation::repair_checklist::safe_required_source_path(path)
                })
                .is_none()
            {
                return Err("each failed item needs one valid production source path");
            }
            let Some(test_name) = tests[0].strip_prefix("require-new-rust-test=") else {
                return Err("each failed item needs a valid Rust test name");
            };
            if !crate::core::implementation::repair_checklist::rust_identifier(test_name) {
                return Err("each failed item needs a valid Rust test name");
            }
            marker_text.push_str(&format!(" {addition}"));
            revised.push(format!("{} {addition}", item.instruction));
        }
    }
    crate::core::implementation::repair_checklist::preflight_source_change_markers(&marker_text)
        .map_err(|_| "failed-item source-change and test markers are invalid")?;
    crate::core::lifecycle::CorrectivePlanItemV1::direction_text(&revised)
        .map_err(|_| "revised checklist instructions are invalid")?;
    Ok(revised)
}
