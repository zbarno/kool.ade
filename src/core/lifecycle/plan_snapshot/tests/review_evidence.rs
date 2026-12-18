use super::*;
use crate::artifacts::planning_store::{PlanningStore, StoreMode};
use crate::core::lifecycle::{GateDecision, PlanSnapshotV1};
use crate::harness::prompt_catalog::{
    CoverageStatus, CoverageV1, FindingKind, ReviewFindingV1, ReviewOutcomeV1, ReviewVerdictV1,
    Severity,
};

fn setup_review() -> (tempfile::TempDir, PlanningStore, PlanSnapshotV1) {
    setup_review_with_selector(false)
}

fn setup_review_with_selector(
    select_evidence: bool,
) -> (tempfile::TempDir, PlanningStore, PlanSnapshotV1) {
    let root = tempfile::tempdir().unwrap();
    crate::artifacts::product_bootstrap::bootstrap_product(root.path(), "Review Evidence Fixture")
        .unwrap();
    let store = PlanningStore::new(uuid::Uuid::new_v4(), root.path(), StoreMode::ManagedLocal);
    let markdown = if select_evidence {
        format!(
            "{}\n## Review Evidence\n\nsealed-workspace-byte-integrity-v1\n",
            spec()
        )
    } else {
        spec()
    };
    let (identity, markdown) = identified(&markdown);
    let contract = crate::core::workflow::feature_contract(&markdown);
    let mut snapshot =
        PlanSnapshotV1::from_feature("CHG-021", &identity, &markdown, &contract).unwrap();
    snapshot.author_run_id = Some(uuid::Uuid::new_v4().hyphenated().to_string());
    snapshot.author_session_id = Some(uuid::Uuid::new_v4().hyphenated().to_string());
    persist_snapshot(&store, &snapshot);
    persist_user_confirmation(&store, &snapshot);
    (root, store, snapshot)
}

// Production boundaries: worker preparation checks before provider dispatch, and both durable
// receipt writers reject the selector before receipt creation. The same persisted selector
// remains valid when loading an already approved historical receipt. No provider or external
// service is used; setup is one temporary PlanningStore.
#[test]
fn selected_historical_review_evidence_is_readable_but_cannot_be_issued_again() {
    let (_root, store, snapshot) = setup_review_with_selector(true);
    let expected_error = "this plan selects sealed-workspace-byte-integrity-v1 review evidence, which this runtime can read from existing receipts but cannot collect for a new review; use a compatible runtime capable of collecting the selected evidence before issuing a new review or arbitration receipt";
    assert_eq!(
        crate::core::lifecycle::plan_snapshot::require_supported_review_evidence_issuance(
            &snapshot,
        )
        .unwrap_err(),
        expected_error
    );

    let receipt = plan_receipt(&snapshot, GateDecision::Approved);
    let verdict = crate::harness::prompt_catalog::ReviewVerdictV1 {
        subject_hash: snapshot.content_hash.clone(),
        examined_files: Vec::new(),
        tested_evidence_ids: Vec::new(),
        unexamined_areas: Vec::new(),
        pass: true,
        outcome: Some(ReviewOutcomeV1::Pass),
        coverage: snapshot
            .requirements
            .iter()
            .map(|requirement| CoverageV1 {
                checklist_observation: None,
                requirement: requirement.stable_id.clone(),
                status: CoverageStatus::Pass,
                evidence: vec![format!("plan:{}", snapshot.uid)],
            })
            .collect(),
        findings: Vec::new(),
        untested: Vec::new(),
    };
    let write_error = crate::core::lifecycle::plan_snapshot::review_change_with_verdict(
        &store, &snapshot, &receipt, &verdict,
    )
    .unwrap_err()
    .to_string();
    assert!(write_error.contains(expected_error));
    assert!(
        crate::core::lifecycle::plan_snapshot::plan_review_receipt(&store, &snapshot)
            .unwrap()
            .is_none(),
        "blocked issuance must not create a receipt"
    );

    let arbitration_error = crate::core::lifecycle::plan_snapshot::arbitration_change(
        &store,
        &snapshot,
        "F-001",
        "plan:fixture",
        &"a".repeat(64),
        "A source quote of enough length.",
        "A sufficiently detailed arbitration rationale for this evidence.",
        &receipt,
        &verdict,
    )
    .unwrap_err()
    .to_string();
    assert!(arbitration_error.contains(expected_error));

    // Seed the record through the historical storage decoder/writer to model a receipt created
    // by the compatible runtime. Public issuance wrappers above are the guarded boundaries.
    let (path, bytes, check) = super::super::store::review_change_with_verdict(
        &store,
        &snapshot,
        &receipt,
        Some(&verdict),
    )
    .unwrap()
    .unwrap();
    store
        .transaction_with_record_revisions(&[(path, bytes)], &[check])
        .unwrap();
    assert_eq!(
        crate::core::lifecycle::plan_snapshot::plan_review_receipt(&store, &snapshot).unwrap(),
        Some(receipt)
    );
    assert_eq!(
        crate::core::lifecycle::plan_snapshot::plan_review_verdict(&store, &snapshot).unwrap(),
        Some(verdict)
    );
    assert!(crate::core::lifecycle::plan_snapshot::has_approved_review(&store, &snapshot).unwrap());
}

fn blocking_verdict(snapshot: &PlanSnapshotV1) -> ReviewVerdictV1 {
    let evidence = format!("plan:{}", snapshot.uid);
    ReviewVerdictV1 {
        subject_hash: snapshot.content_hash.clone(),
        examined_files: Vec::new(),
        tested_evidence_ids: Vec::new(),
        unexamined_areas: Vec::new(),
        pass: false,
        outcome: Some(ReviewOutcomeV1::BlockingFindings),
        coverage: snapshot
            .requirements
            .iter()
            .enumerate()
            .map(|(index, requirement)| CoverageV1 {
                checklist_observation: None,
                requirement: requirement.stable_id.clone(),
                status: if index == 0 {
                    CoverageStatus::Fail
                } else {
                    CoverageStatus::Pass
                },
                evidence: vec![evidence.clone()],
            })
            .collect(),
        findings: vec![ReviewFindingV1 {
            id: "F-EVIDENCE".into(),
            requirement: snapshot.requirements[0].stable_id.clone(),
            location_detail: None,
            rationale: String::new(),
            affected_requirement_ids: Vec::new(),
            suggested_action: None,
            severity: Severity::High,
            kind: FindingKind::Requirements,
            scope: None,
            location: "requirement evidence binding".into(),
            evidence: vec![evidence],
            repro: Some("The finding cites the exact plan snapshot.".into()),
            proposed_correction: "Bind the saved evidence references to the receipt.".into(),
        }],
        untested: Vec::new(),
    }
}

// Production boundary: durable plan-review write and reopen validation. A validator-only unit
// test cannot prove both record creation and record loading enforce receipt evidence membership.
// Invariant: every finding and coverage reference is cited by its associated review receipt.
// External dependencies: none. Setup cost: temporary local planning stores with no model calls.
#[test]
fn review_evidence_must_be_receipt_bound_on_write_and_read() {
    for target in ["finding", "coverage"] {
        let (_root, store, snapshot) = setup_review();
        let receipt = plan_receipt(&snapshot, GateDecision::Rejected);
        let mut verdict = blocking_verdict(&snapshot);
        if target == "finding" {
            verdict.findings[0].evidence[0] = "uncited:fabricated-source".into();
        } else {
            verdict.coverage[0].evidence[0] = "uncited:fabricated-source".into();
        }
        assert!(
            crate::core::lifecycle::plan_snapshot::review_change_with_verdict(
                &store, &snapshot, &receipt, &verdict,
            )
            .is_err(),
            "uncited {target} evidence must be rejected before persistence"
        );
    }

    for target in ["finding", "coverage"] {
        let (_root, store, snapshot) = setup_review();
        let receipt = plan_receipt(&snapshot, GateDecision::Rejected);
        let verdict = blocking_verdict(&snapshot);
        persist_review(&store, &snapshot, &receipt, &verdict);
        let path = store.root.join(format!(
            "state/lifecycle_plan_reviews/{}.json",
            snapshot.uid
        ));
        let mut record: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let evidence = if target == "finding" {
            &mut record["verdict"]["findings"][0]["evidence"][0]
        } else {
            &mut record["verdict"]["coverage"][0]["evidence"][0]
        };
        *evidence = serde_json::Value::String("uncited:fabricated-source".into());
        std::fs::write(&path, serde_json::to_vec_pretty(&record).unwrap()).unwrap();
        assert!(
            crate::core::lifecycle::plan_snapshot::plan_review_verdict(&store, &snapshot).is_err(),
            "uncited {target} evidence must be rejected after loading the durable record"
        );
    }
}

/// Production boundary: the persisted verdict loader used by
/// `available_feature_actions` rejects a receipt for a different plan hash.
/// A validator-only test would not prove durable action generation cannot
/// surface the stale verdict. Uses a temporary local store and no services.
#[test]
fn stale_persisted_verdict_is_not_available_to_production_actions() {
    let (_root, store, snapshot) = setup_review();
    let receipt = plan_receipt(&snapshot, GateDecision::Rejected);
    let verdict = blocking_verdict(&snapshot);
    persist_review(&store, &snapshot, &receipt, &verdict);
    let path = store.root.join(format!(
        "state/lifecycle_plan_reviews/{}.json",
        snapshot.uid
    ));
    let mut record: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    record["verdict"]["subjectHash"] = serde_json::Value::String("b".repeat(64));
    std::fs::write(&path, serde_json::to_vec_pretty(&record).unwrap()).unwrap();

    assert!(
        crate::core::lifecycle::plan_snapshot::plan_review_verdict(&store, &snapshot).is_err(),
        "action generation must not receive a verdict bound to another plan snapshot"
    );
}
