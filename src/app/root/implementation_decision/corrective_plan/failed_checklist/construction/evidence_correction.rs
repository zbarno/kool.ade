pub(in super::super) fn validate_evidence_correction_contract(
    view: &crate::ui::task_detail::FailedChecklistView,
    prior_plan: &crate::core::lifecycle::CorrectivePlanV1,
    instructions: &[String],
) -> anyhow::Result<()> {
    let is_correction = prior_plan
        .failed_checklist
        .as_ref()
        .is_some_and(|failed| failed.prior_plan.failed_checklist.is_none());
    anyhow::ensure!(
        view.evidence_correction == is_correction
            && (is_correction == !view.alias_proofs.is_empty())
            && (!is_correction
                || view.alias_proofs.iter().any(|proof| {
                    view.items
                        .get(usize::from(proof.item_index))
                        .is_some_and(|item| {
                            item.prior_item_uid == proof.item_uid && !item.finding_ids.is_empty()
                        })
                })),
        "The failed-checklist action type no longer matches the adopted plan. Refresh Task Details."
    );
    if !is_correction {
        return Ok(());
    }
    anyhow::ensure!(
        instructions.len() == prior_plan.items.len()
            && view.items.len() == prior_plan.items.len()
            && view
                .items
                .iter()
                .zip(&prior_plan.items)
                .all(|(view, prior)| {
                    view.prior_item_uid == prior.item_uid && view.instruction == prior.instruction
                }),
        "The complete evidence-correction checklist no longer matches the adopted plan."
    );
    anyhow::ensure!(
        !view
            .items
            .iter()
            .zip(&prior_plan.items)
            .any(|(view_item, prior_item)| {
                view_item.finding_ids.is_empty()
                    && prior_item.instruction.split_whitespace().any(|token| {
                        token
                            .strip_prefix("require-new-rust-test=")
                            .is_some_and(|name| !name.is_empty())
                    })
            }),
        "Evidence correction cannot preserve a passed item with a fixed Rust test name."
    );
    let mut test_names = std::collections::HashSet::new();
    let prior_test_names = prior_plan
        .items
        .iter()
        .flat_map(|item| item.instruction.split_whitespace())
        .filter_map(|token| token.strip_prefix("require-new-rust-test="))
        .collect::<std::collections::HashSet<_>>();
    for ((view_item, prior_item), instruction) in
        view.items.iter().zip(&prior_plan.items).zip(instructions)
    {
        if view_item.finding_ids.is_empty() {
            anyhow::ensure!(
                instruction == &prior_item.instruction,
                "Passed checklist items must remain unchanged."
            );
            continue;
        }
        let tokens = instruction.split_whitespace().collect::<Vec<_>>();
        let values = |name: &str| {
            tokens
                .iter()
                .filter_map(|token| token.strip_prefix(&format!("{name}=")))
                .collect::<Vec<_>>()
        };
        let sources = values("require-source-change");
        let tests = values("require-new-rust-test");
        let calls = values("require-test-calls");
        anyhow::ensure!(
            sources.len() == 1 && tests.len() == 1 && calls.len() == 1,
            "Every failed item needs exactly one source, fresh test, and test-calls marker."
        );
        anyhow::ensure!(
            crate::core::implementation::repair_checklist::safe_required_source_path(sources[0]),
            "Every failed item needs a valid production source path."
        );
        let prior_sources = prior_item
            .instruction
            .split_whitespace()
            .filter_map(|token| token.strip_prefix("require-source-change="))
            .collect::<Vec<_>>();
        anyhow::ensure!(
            prior_sources.is_empty()
                || (prior_sources.len() == 1 && sources[0] == prior_sources[0]),
            "Every failed item must retain its previously required source path."
        );
        anyhow::ensure!(
            crate::core::implementation::repair_checklist::rust_identifier(tests[0])
                && test_names.insert(tests[0])
                && !prior_test_names.contains(tests[0]),
            "Every failed item needs a unique Rust test name unused by the prior checklist."
        );
        let call_names = calls[0].split(',').collect::<Vec<_>>();
        let unique_calls = call_names.iter().collect::<std::collections::HashSet<_>>();
        anyhow::ensure!(
            call_names.len() >= 2
                && unique_calls.len() == call_names.len()
                && call_names.iter().all(|name| {
                    crate::core::implementation::repair_checklist::rust_identifier(name)
                }),
            "Every failed item needs at least two distinct test-call identifiers."
        );
    }
    Ok(())
}

pub(in super::super) fn exact_alias_proofs_match(
    view: &crate::ui::task_detail::FailedChecklistView,
    trusted: &[crate::core::implementation::FailedChecklistAliasProof],
) -> bool {
    view.alias_proofs.len() == trusted.len()
        && view.alias_proofs.iter().zip(trusted).all(|(view, proof)| {
            view.item_index == proof.item_index
                && view.item_uid == proof.item_uid
                && view.changed_path == proof.changed_path
                && view.test_name == proof.test_name
                && view.source_blob_sha256 == proof.source_blob_sha256
        })
}
