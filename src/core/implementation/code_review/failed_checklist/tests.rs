use super::super::CodeReviewReceiptV1;
use super::validation::{expected_items, pairs, validate_failed_verdict};
use crate::core::lifecycle::{CorrectivePlanItemV1, CorrectivePlanV1};
use sha2::Digest as _;

#[path = "tests/fixtures.rs"]
mod fixtures;
#[path = "tests/production_evidence.rs"]
mod production_evidence;
#[path = "tests/receipt_binding.rs"]
mod receipt_binding;
#[path = "tests/relocation.rs"]
mod relocation;
#[path = "tests/validation.rs"]
mod validation;

fn plan() -> CorrectivePlanV1 {
    let decision_uid = "00000000-0000-4000-8000-00000000002a";
    CorrectivePlanV1 {
        decision_uid: decision_uid.into(),
        source_message_id: "synthetic-direction".into(),
        source_context_sha256: "a".repeat(64),
        direction_sha256: format!("{:x}", sha2::Sha256::digest(direction_text().as_bytes())),
        task_spec_sha256: "c".repeat(64),
        approved_plan_sha256: "d".repeat(64),
        rejected_head_sha: "e".repeat(40),
        rejected_diff_sha256: "f".repeat(64),
        rejected_subject_sha256: "1".repeat(64),
        rejected_receipt_uid: "00000000-0000-4000-8000-000000000022".into(),
        failed_checklist: None,
        blocking_finding_ids: vec!["finding-a".into()],
        prior_review_bindings: Vec::new(),
        prior_grant: crate::core::lifecycle::ConsolidatedRepairAuthorizationV1 {
            task_uid: "00000000-0000-4000-8000-000000000023".into(),
            approved_plan_sha256: "d".repeat(64),
            source_message_id: "prior-direction".into(),
            source_context_sha256: "2".repeat(64),
            direction_decision_uid: "00000000-0000-4000-8000-000000000024".into(),
            direction_revision: 1,
            direction_created_at_unix_ms: 1,
            direction_sha256: "3".repeat(64),
            review_receipt_uid: "00000000-0000-4000-8000-000000000025".into(),
            review_subject_sha256: "4".repeat(64),
            review_diff_sha256: "5".repeat(64),
            reviewed_head_sha: "6".repeat(40),
            blocking_finding_ids: vec!["finding-a".into()],
            authorized_at_revision: 1,
            consumed: true,
            prior_review_bindings: Vec::new(),
            corrective_plan: None,
        },
        items: vec![
            CorrectivePlanItemV1 {
                item_uid: item_uid(decision_uid, 1),
                instruction: "require-new-rust-tests first item".into(),
            },
            CorrectivePlanItemV1 {
                item_uid: item_uid(decision_uid, 2),
                instruction: "second item".into(),
            },
        ],
    }
}

fn item_uid(decision_uid: &str, ordinal: usize) -> String {
    uuid::Uuid::new_v5(
        &uuid::Uuid::NAMESPACE_URL,
        format!("koolade:corrective-plan:{decision_uid}:{ordinal}").as_bytes(),
    )
    .hyphenated()
    .to_string()
}

fn direction_text() -> String {
    "repair-checklist item-1 require-new-rust-tests first item item-2 second item".into()
}

fn failed_receipt() -> CodeReviewReceiptV1 {
    failed_receipt_for_plan(&plan())
}

fn failed_receipt_for_plan(plan: &CorrectivePlanV1) -> CodeReviewReceiptV1 {
    let expected = expected_items(plan).unwrap();
    let mut receipt = crate::core::implementation::code_review::tests::receipt();
    let mut markers = expected.keys().cloned().collect::<Vec<_>>();
    markers.sort_by_key(|marker| {
        marker
            .rsplit('/')
            .next()
            .and_then(|ordinal| ordinal.parse::<usize>().ok())
            .unwrap_or(usize::MAX)
    });
    receipt
        .evidence_ids
        .push("validated-repair-checklist-v1".into());
    receipt.requirements.extend(markers.clone());
    receipt.verdict.pass = false;
    receipt.verdict.outcome =
        Some(crate::harness::prompt_catalog::ReviewOutcomeV1::BlockingFindings);
    let mut coverage = markers
        .iter()
        .map(|marker| crate::harness::prompt_catalog::CoverageV1 {
            requirement: marker.clone(),
            status: crate::harness::prompt_catalog::CoverageStatus::Fail,
            evidence: vec!["validated-repair-checklist-v1".into()],
            checklist_observation: None,
        })
        .collect::<Vec<_>>();
    coverage.push(crate::harness::prompt_catalog::CoverageV1 {
        requirement: "AC-1".into(),
        status: crate::harness::prompt_catalog::CoverageStatus::Pass,
        evidence: vec!["verified-test-report-0".into()],
        checklist_observation: None,
    });
    receipt.verdict.coverage = coverage;
    receipt.verdict.findings = vec![
        finding("finding-b", &[&markers[1], &markers[0]]),
        finding("finding-a", &[&markers[0]]),
    ];
    receipt.affected_paths = vec!["src/lib.rs".into()];
    receipt.verdict.examined_files = receipt.affected_paths.clone();
    for finding in &mut receipt.verdict.findings {
        finding.location_detail = Some(crate::harness::prompt_catalog::ReviewLocationV1 {
            file: "src/lib.rs".into(),
            line_start: Some(1),
            line_end: Some(1),
        });
    }
    receipt
}

fn finding(id: &str, affected: &[&str]) -> crate::harness::prompt_catalog::ReviewFindingV1 {
    serde_json::from_value(serde_json::json!({
        "id": id,
        "requirement": affected[0],
        "severity": "high",
        "category": "correctness",
        "scope": "blocking",
        "location": "src/lib.rs:1",
        "location_detail": {"file":"src/lib.rs", "line_start":1, "line_end":1},
        "evidence": ["validated-repair-checklist-v1"],
        "repro": null,
        "proposed_correction": "correct the observed issue",
        "rationale": "The observed result violates the required behavior.",
        "affected_requirement_ids": affected,
        "suggested_action": "repair"
    }))
    .unwrap()
}

#[test]
fn expected_items_use_canonical_direction_ordinals_and_prior_item_ids() {
    let expected = expected_items(&plan()).unwrap();
    assert_eq!(expected.len(), 2);
    assert_eq!(
        expected["direction_item=00000000-0000-4000-8000-00000000002a/1"],
        plan().items[0].item_uid
    );
    let mut malformed = plan();
    malformed.decision_uid = "00000000-0000-4000-8000-00000000002a".to_uppercase();
    assert!(expected_items(&malformed).is_err());
    malformed = plan();
    malformed.items.pop();
    assert!(expected_items(&malformed).is_err());
}

#[test]
fn failed_verdict_returns_sorted_unique_many_to_many_pairs() {
    let receipt = failed_receipt();
    let expected = expected_items(&plan()).unwrap();
    validate_failed_verdict(&receipt, &expected).unwrap();
    assert_eq!(
        pairs(&receipt, &expected).unwrap(),
        vec![
            ("finding-a".into(), plan().items[0].item_uid.clone()),
            ("finding-b".into(), plan().items[1].item_uid.clone()),
            ("finding-b".into(), plan().items[0].item_uid.clone()),
        ]
    );
}

#[test]
fn mixed_pass_fail_is_valid_but_pass_unable_untested_and_partial_checklists_are_not() {
    let expected = expected_items(&plan()).unwrap();
    let mut mixed = failed_receipt();
    mixed.verdict.coverage[1].status = crate::harness::prompt_catalog::CoverageStatus::Pass;
    mixed.verdict.findings[0].requirement = mixed.requirements[1].clone();
    mixed.verdict.findings[0].affected_requirement_ids = vec![mixed.requirements[1].clone()];
    validate_failed_verdict(&mixed, &expected).unwrap();
    assert_eq!(pairs(&mixed, &expected).unwrap().len(), 2);
    let mut candidate = failed_receipt();
    candidate.verdict.pass = true;
    assert!(validate_failed_verdict(&candidate, &expected).is_err());
    candidate = failed_receipt();
    candidate.verdict.outcome = Some(crate::harness::prompt_catalog::ReviewOutcomeV1::ReviewUnable);
    assert!(validate_failed_verdict(&candidate, &expected).is_err());
    candidate = failed_receipt();
    candidate.verdict.coverage[0].status = crate::harness::prompt_catalog::CoverageStatus::Untested;
    assert!(validate_failed_verdict(&candidate, &expected).is_err());
    candidate = failed_receipt();
    candidate.verdict.coverage[1].status = crate::harness::prompt_catalog::CoverageStatus::Pass;
    candidate.verdict.findings[0].affected_requirement_ids =
        vec![candidate.requirements[2].clone()];
    assert!(validate_failed_verdict(&candidate, &expected).is_err());
    candidate = failed_receipt();
    candidate.requirements.pop();
    assert!(validate_failed_verdict(&candidate, &expected).is_err());
    candidate = failed_receipt();
    candidate.requirements.push("direction_item=extra/3".into());
    assert!(validate_failed_verdict(&candidate, &expected).is_err());
}

#[test]
fn rejects_invalid_case_unknown_markers_and_missing_finding_links() {
    let expected = expected_items(&plan()).unwrap();
    let marker = "direction_item=00000000-0000-4000-8000-00000000002a/1";
    let mut candidate = failed_receipt();
    candidate.requirements[1] = marker.to_uppercase();
    assert!(validate_failed_verdict(&candidate, &expected).is_err());
    candidate = failed_receipt();
    candidate.verdict.findings[0].affected_requirement_ids[0] = "direction_item=unknown/1".into();
    assert!(validate_failed_verdict(&candidate, &expected).is_err());
    candidate = failed_receipt();
    candidate.verdict.findings[0]
        .affected_requirement_ids
        .clear();
    assert!(validate_failed_verdict(&candidate, &expected).is_err());
}

#[test]
fn generated_child_receipt_is_loaded_from_disk_and_binds_distinct_ids() {
    let dir = tempfile::tempdir().unwrap();
    let mut receipt = failed_receipt();
    let planning_item_uid = "00000000-0000-4000-8000-000000000031";
    let lifecycle_task_uid = "00000000-0000-4000-8000-000000000032";
    let ticket_feature_id = "F77";
    receipt.task_uid = planning_item_uid.into();
    receipt.feature_uid = ticket_feature_id.into();
    assert_ne!(receipt.task_uid, lifecycle_task_uid);
    assert_ne!(receipt.task_uid, receipt.feature_uid);
    assert_ne!(receipt.feature_uid, lifecycle_task_uid);
    receipt.evidence_ids.extend([
        "checklist-test-bindings-v1".into(),
        "application-verification-results-v1".into(),
        "diff-0".into(),
    ]);
    let report = serde_json::json!({
        "status": "complete",
        "blocker_disposition": "none",
        "summary": "synthetic verification complete",
        "acceptance_criteria": [],
        "verification": ["cargo test --locked --lib"],
        "remaining": []
    })
    .to_string();
    std::fs::write(dir.path().join("verified-report.json"), report.as_bytes()).unwrap();
    let report = std::fs::read_to_string(dir.path().join("verified-report.json")).unwrap();
    let verification = super::super::review::evidence::from_bound_report(
        planning_item_uid,
        &receipt.head_sha,
        &report,
    )
    .unwrap()
    .unwrap();
    receipt.review_evidence_sha256 =
        super::super::review::evidence::retry_evidence_hash(Some(&verification)).unwrap();
    assert!(!receipt.review_evidence_sha256.is_empty());
    for row in &mut receipt.verdict.coverage {
        row.evidence.extend([
            "diff-0".into(),
            "verified-test-report-0".into(),
            "application-verification-results-v1".into(),
        ]);
    }
    for finding in &mut receipt.verdict.findings {
        finding.evidence = vec!["diff-0".into()];
    }
    std::fs::write(
        dir.path().join("code-review-v1.json"),
        serde_json::to_vec(&receipt).unwrap(),
    )
    .unwrap();

    let loaded = super::super::load_receipt(dir.path(), &receipt.task_uid)
        .unwrap()
        .unwrap();
    let expected = expected_items(&plan()).unwrap();
    validate_failed_verdict(&loaded, &expected).unwrap();
    let bytes = serde_json::to_vec(&loaded).unwrap();
    assert_eq!(super::super::digest(&bytes).len(), 64);
    assert_eq!(
        loaded.review_evidence_sha256,
        super::super::review::evidence::retry_evidence_hash(Some(&verification)).unwrap()
    );
    assert_eq!(pairs(&loaded, &expected).unwrap().len(), 3);

    let mut tampered = loaded;
    tampered.verdict.outcome = Some(crate::harness::prompt_catalog::ReviewOutcomeV1::Pass);
    std::fs::write(
        dir.path().join("code-review-v1.json"),
        serde_json::to_vec(&tampered).unwrap(),
    )
    .unwrap();
    assert!(super::super::load_receipt(dir.path(), &receipt.task_uid).is_err());
}
