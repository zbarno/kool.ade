use super::super::CodeReviewReceiptV1;
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn expected_items(
    plan: &crate::core::lifecycle::CorrectivePlanV1,
) -> anyhow::Result<BTreeMap<String, String>> {
    let decision = uuid::Uuid::parse_str(&plan.decision_uid)
        .ok()
        .filter(|uid| uid.hyphenated().to_string() == plan.decision_uid)
        .ok_or_else(|| anyhow::anyhow!("invalid checklist"))?;
    anyhow::ensure!((2..=12).contains(&plan.items.len()), "invalid checklist");
    let result = plan
        .items
        .iter()
        .enumerate()
        .map(|(index, item)| {
            (
                format!("direction_item={}/{}", decision.hyphenated(), index + 1),
                item.item_uid.clone(),
            )
        })
        .collect::<BTreeMap<_, _>>();
    anyhow::ensure!(result.len() == plan.items.len(), "invalid checklist");
    Ok(result)
}

pub(super) fn validate_test_marker(direction_text: &str) -> anyhow::Result<()> {
    let count = direction_text
        .split_ascii_whitespace()
        .filter(|token| *token == "require-new-rust-tests")
        .count();
    let items = crate::core::lifecycle::CorrectivePlanItemV1::parse_direction(
        "00000000-0000-4000-8000-000000000001",
        direction_text,
    )?;
    anyhow::ensure!(
        count == 1
            && items.first().is_some_and(|item| {
                item.instruction
                    .split_ascii_whitespace()
                    .any(|token| token == "require-new-rust-tests")
            }),
        "invalid checklist marker"
    );
    Ok(())
}

pub(super) fn validate_report_bindings(
    report: &str,
    expected: &BTreeMap<String, String>,
    receipt: &CodeReviewReceiptV1,
) -> anyhow::Result<()> {
    let checklist = super::super::review::evidence::ValidatedRepairChecklist {
        text: String::new(),
        requirement_ids: expected.keys().cloned().collect(),
        requires_new_rust_tests: true,
    };
    let bindings = super::super::review::checklist_binding::report_bindings(report, &checklist)?;
    anyhow::ensure!(
        bindings.len() == expected.len()
            && super::exactly_once(&receipt.evidence_ids, "checklist-test-bindings-v1"),
        "complete generated checklist report bindings are required"
    );
    Ok(())
}

pub(super) fn validate_failed_verdict(
    receipt: &CodeReviewReceiptV1,
    expected: &BTreeMap<String, String>,
) -> anyhow::Result<()> {
    use crate::harness::prompt_catalog::{CoverageStatus, FindingScopeV1, ReviewOutcomeV1};
    let markers = expected.keys().cloned().collect::<BTreeSet<_>>();
    anyhow::ensure!(
        !receipt.verdict.pass
            && receipt.verdict.outcome == Some(ReviewOutcomeV1::BlockingFindings)
            && super::super::checklist_evidence::complete_direction_matrix(receipt)
            && receipt.verdict.untested.iter().all(|requirement| {
                !requirement
                    .to_ascii_lowercase()
                    .starts_with("direction_item=")
            })
            && super::exactly_once(&receipt.evidence_ids, "validated-repair-checklist-v1"),
        "invalid verdict"
    );
    let marker_requirements = receipt
        .requirements
        .iter()
        .filter(|value| value.to_ascii_lowercase().starts_with("direction_item="))
        .collect::<Vec<_>>();
    anyhow::ensure!(
        marker_requirements.len() == expected.len()
            && marker_requirements
                .iter()
                .all(|id| markers.contains(id.as_str()))
            && expected.keys().all(|id| {
                marker_requirements
                    .iter()
                    .filter(|actual| **actual == id)
                    .count()
                    == 1
            }),
        "invalid requirements"
    );
    let coverage_markers = receipt
        .verdict
        .coverage
        .iter()
        .filter(|row| {
            row.requirement
                .to_ascii_lowercase()
                .starts_with("direction_item=")
        })
        .collect::<Vec<_>>();
    anyhow::ensure!(coverage_markers.len() == expected.len(), "invalid coverage");
    let mut failed = BTreeSet::new();
    for id in expected.keys() {
        let rows = coverage_markers
            .iter()
            .filter(|row| row.requirement == *id)
            .collect::<Vec<_>>();
        anyhow::ensure!(
            rows.len() == 1 && rows[0].status != CoverageStatus::Untested,
            "invalid coverage"
        );
        if rows[0].status == CoverageStatus::Fail {
            failed.insert(id.clone());
        }
    }
    let blocking = receipt
        .verdict
        .findings
        .iter()
        .filter(|finding| finding.scope == Some(FindingScopeV1::Blocking))
        .collect::<Vec<_>>();
    anyhow::ensure!(!blocking.is_empty(), "no blocking findings");
    for finding in blocking {
        let affected_markers = finding
            .affected_requirement_ids
            .iter()
            .filter(|id| id.to_ascii_lowercase().starts_with("direction_item="))
            .collect::<Vec<_>>();
        anyhow::ensure!(
            !affected_markers.is_empty()
                && affected_markers
                    .iter()
                    .all(|id| { markers.contains(id.as_str()) && failed.contains(id.as_str()) }),
            "invalid affected markers"
        );
    }
    let referenced = receipt
        .verdict
        .findings
        .iter()
        .filter(|finding| finding.scope == Some(FindingScopeV1::Blocking))
        .flat_map(|finding| finding.affected_requirement_ids.iter())
        .filter(|id| failed.contains(id.as_str()))
        .cloned()
        .collect::<BTreeSet<_>>();
    anyhow::ensure!(referenced == failed, "incomplete failed marker references");
    Ok(())
}

pub(super) fn pairs(
    receipt: &CodeReviewReceiptV1,
    expected: &BTreeMap<String, String>,
) -> anyhow::Result<Vec<(String, String)>> {
    use crate::harness::prompt_catalog::{CoverageStatus, FindingScopeV1};
    let failed = receipt
        .verdict
        .coverage
        .iter()
        .filter(|row| row.status == CoverageStatus::Fail)
        .map(|row| row.requirement.as_str())
        .collect::<BTreeSet<_>>();
    let mut result = BTreeSet::new();
    for finding in &receipt.verdict.findings {
        if finding.scope != Some(FindingScopeV1::Blocking) {
            continue;
        }
        for marker in &finding.affected_requirement_ids {
            if failed.contains(marker.as_str())
                && let Some(item_uid) = expected.get(marker)
            {
                result.insert((finding.id.clone(), item_uid.clone()));
            }
        }
    }
    anyhow::ensure!(!result.is_empty(), "invalid pairs");
    Ok(result.into_iter().collect())
}

pub(super) fn failed_item_indexes(
    receipt: &CodeReviewReceiptV1,
    expected: &BTreeMap<String, String>,
) -> anyhow::Result<Vec<u8>> {
    use crate::harness::prompt_catalog::CoverageStatus;
    let mut indexes = receipt
        .verdict
        .coverage
        .iter()
        .filter(|row| row.status == CoverageStatus::Fail)
        .filter_map(|row| {
            let item_uid = expected.get(&row.requirement)?;
            expected
                .iter()
                .find_map(|(marker, uid)| (uid == item_uid).then_some(marker))
                .and_then(|marker| marker.rsplit('/').next())
                .and_then(|number| number.parse::<u8>().ok())
                .and_then(|number| number.checked_sub(1))
        })
        .collect::<Vec<_>>();
    indexes.sort_unstable();
    indexes.dedup();
    anyhow::ensure!(!indexes.is_empty(), "invalid failed checklist indexes");
    Ok(indexes)
}
