use super::*;
use crate::harness::prompt_catalog::{CoverageStatus, CoverageV1, ReviewVerdictV1};

#[path = "visual_review/forged_screenshot.rs"]
mod forged_screenshot;
#[path = "visual_review/mixed_evidence.rs"]
mod mixed_evidence;
#[path = "visual_review/untested.rs"]
mod untested;

fn run_visual_review(
    visual_scenario_count: usize,
    cited_scenario_count: usize,
    inspected_scenario_count: usize,
    driver_assertion_status: QaAssertionStatus,
) -> (
    QaResultV1,
    Option<crate::core::lifecycle::GateReceipt>,
    RuntimeQaStore,
    tempfile::TempDir,
    String,
) {
    run_visual_review_with_test_evidence(
        visual_scenario_count,
        cited_scenario_count,
        inspected_scenario_count,
        driver_assertion_status,
        false,
        Vec::new(),
    )
}

fn run_visual_review_with_test_evidence(
    visual_scenario_count: usize,
    cited_scenario_count: usize,
    inspected_scenario_count: usize,
    driver_assertion_status: QaAssertionStatus,
    include_test_evidence: bool,
    reviewer_unexamined_areas: Vec<String>,
) -> (
    QaResultV1,
    Option<crate::core::lifecycle::GateReceipt>,
    RuntimeQaStore,
    tempfile::TempDir,
    String,
) {
    let (mut request, mut scenarios, lease) = fixture();
    let functional_test_evidence = if include_test_evidence {
        let execution_id = uuid::Uuid::new_v4().hyphenated().to_string();
        let test_task_id = uuid::Uuid::new_v4().hyphenated().to_string();
        request.planning_item_uid = Some(test_task_id.clone());
        vec![crate::runtime_qa::QaFunctionalTestEvidenceV1 {
            task_uid: request.parent_task_uid.clone(),
            complete_diff_hash: request.complete_diff_hash.clone(),
            review_subject_sha256: request.review_subject_sha256.clone(),
            receipt: crate::project_runtime::RuntimeReceiptV1 {
                schema_version: 1,
                receipt_id: uuid::Uuid::new_v4().hyphenated().to_string(),
                operation: crate::project_runtime::RuntimeOperation::Test,
                task_id: test_task_id,
                target_id: request.target_id.clone().unwrap(),
                source_sha: request.code_head_sha.clone(),
                recipe_id: Some("approved-test".into()),
                state: crate::project_runtime::RuntimeReceiptState::Passed,
                exit_code: Some(0),
                artifact_hashes: Default::default(),
                prepared_dependency_ids: Vec::new(),
                log_reference: Some(execution_id.clone()),
                observed_at_unix_ms: 1,
            },
            approved_dependency_ids: Vec::new(),
            execution_id,
            approved_recipe_argv_sha256: "a".repeat(64),
            named_results: vec!["test module::behavior ... ok".into()],
        }]
    } else {
        Vec::new()
    };
    scenarios[0].visual_expectations =
        vec!["Text and controls are readable without overlap".into()];
    while scenarios.len() < visual_scenario_count {
        let mut scenario = scenarios[0].clone();
        scenario.id = uuid::Uuid::new_v4().hyphenated().to_string();
        scenarios.push(scenario);
    }
    let reviewer_run = uuid::Uuid::new_v4().hyphenated().to_string();
    let reviewer_session = uuid::Uuid::new_v4().hyphenated().to_string();
    let prompt = reviewer_prompt(&request, &reviewer_run, &reviewer_session);
    let temp = tempfile::tempdir().unwrap();
    let store = RuntimeQaStore::new(temp.path().join("qa"));
    let mut driver = FakeDriver {
        calls: 0,
        assertion_status: driver_assertion_status,
        failure_before_actions: false,
        failure_on_call: None,
    };
    let mut reviewer =
        |evidence: &QaEvidenceManifestV1,
         candidate: &QaResultV1,
         screenshots: &[crate::runtime_qa::QaScreenshotArtifactV1]| {
            assert_eq!(candidate.outcome, QaOutcome::Incomplete);
            assert_eq!(
                candidate.coverage.requirements[0].status,
                crate::runtime_qa::QaCoverageStatus::Untested
            );
            let cited_screenshots = screenshots
                .iter()
                .take(cited_scenario_count)
                .collect::<Vec<_>>();
            assert!(!cited_screenshots.is_empty());
            let inspected_screenshots = screenshots
                .iter()
                .take(inspected_scenario_count)
                .collect::<Vec<_>>();
            for screenshot in &inspected_screenshots {
                assert!(image::load_from_memory(&screenshot.bytes).is_ok());
            }
            let mut evidence_refs = Vec::new();
            for screenshot in &cited_screenshots {
                let metadata = evidence
                    .screenshots
                    .iter()
                    .find(|item| item.id == screenshot.id)
                    .unwrap();
                evidence_refs.push(metadata.source_action.to_string());
                evidence_refs.push(screenshot.id.clone());
            }
            evidence_refs.extend(
                evidence
                    .functional_test_evidence
                    .iter()
                    .map(|item| item.evidence_id()),
            );
            Ok(ReviewVerdictV1 {
                subject_hash: crate::runtime_qa::qa_review_subject_sha256(
                    &request, candidate, evidence,
                )?,
                examined_files: Vec::new(),
                tested_evidence_ids: inspected_screenshots
                    .iter()
                    .map(|screenshot| screenshot.id.clone())
                    .collect(),
                unexamined_areas: reviewer_unexamined_areas.clone(),
                pass: true,
                outcome: Some(crate::harness::prompt_catalog::ReviewOutcomeV1::Pass),
                coverage: vec![CoverageV1 {
                    checklist_observation: None,
                    requirement: request.requirement_ids[0].clone(),
                    status: CoverageStatus::Pass,
                    evidence: evidence_refs,
                }],
                findings: Vec::new(),
                untested: Vec::new(),
            })
        };
    let (result, receipt) = RuntimeQaOrchestrator::new(&store)
        .execute_reviewed(
            QaExecutionContext {
                functional_test_evidence: &functional_test_evidence,
                request: &request,
                scenarios: &scenarios,
                authorization: QaTargetAuthorization::Web(&lease),
                driver: &mut driver,
                reviewer_execution_id: &reviewer_run,
                reviewer_session_id: &reviewer_session,
                prompt,
            },
            &mut reviewer,
        )
        .unwrap();
    (result, receipt, store, temp, request.qa_run_id)
}

// The orchestration boundary must accept a visual-only criterion only after an
// audited reviewer inspection; provider MCP tests separately verify tool access.
// This unit path uses in-memory QA storage and a fake reviewer, with no Docker or API.
#[test]
fn visual_only_coverage_requires_and_accepts_audited_screenshot_inspection() {
    let (result, receipt, store, _temp, run_id) =
        run_visual_review(1, 1, 1, QaAssertionStatus::Untested);
    assert_eq!(result.outcome, QaOutcome::Pass);
    assert_eq!(
        result.coverage.requirements[0].status,
        crate::runtime_qa::QaCoverageStatus::Observed
    );
    assert_eq!(
        result.review_coverage[0].status,
        crate::runtime_qa::QaReviewCoverageStatusV1::Pass
    );
    assert_eq!(
        receipt.unwrap().decision,
        crate::core::lifecycle::GateDecision::Approved
    );
    let (_, _, evidence, stored) = store.load_run(&run_id).unwrap();
    assert_eq!(evidence.assertions[0].status, QaAssertionStatus::Passed);
    assert!(evidence.logs.iter().any(|line| {
        line == "independent reviewer inspected screenshot pixels for every visual scenario"
    }));
    assert!(!evidence.logs.iter().any(|line| {
        line == super::super::VISUAL_REVIEW_PENDING_LOG
            || line.contains("selected reviewer cannot inspect screenshot pixels")
    }));
    assert!(
        evidence.assertions[0]
            .observed
            .contains("reviewer inspected the redacted screenshot")
    );
    assert_eq!(stored, result);
}

/// Production boundary: a reviewer verdict that updates visual assertions and
/// then fails finding mapping must persist as blocked without reviewer-derived
/// evidence. A helper-only test cannot prove the orchestrator stores the
/// rollback; this uses its in-memory store and fake driver/reviewer, with no
/// Docker, SSH, network, credentials, or browser and low setup cost.
#[test]
fn rejected_review_does_not_persist_visual_assertions_from_partial_apply() {
    use crate::harness::prompt_catalog::{
        FindingKind, ReviewFindingActionV1, ReviewFindingV1, Severity,
    };

    let (request, mut scenarios, lease) = fixture();
    scenarios[0].visual_expectations = vec!["Controls remain readable".into()];
    let reviewer_run = uuid::Uuid::new_v4().hyphenated().to_string();
    let reviewer_session = uuid::Uuid::new_v4().hyphenated().to_string();
    let prompt = reviewer_prompt(&request, &reviewer_run, &reviewer_session);
    let temp = tempfile::tempdir().unwrap();
    let store = RuntimeQaStore::new(temp.path().join("qa"));
    let mut driver = FakeDriver {
        calls: 0,
        assertion_status: QaAssertionStatus::Untested,
        failure_before_actions: false,
        failure_on_call: None,
    };
    let mut reviewer = |evidence: &QaEvidenceManifestV1,
                        candidate: &QaResultV1,
                        screenshots: &[QaScreenshotArtifactV1]| {
        Ok(ReviewVerdictV1 {
            subject_hash: crate::runtime_qa::qa_review_subject_sha256(
                &request, candidate, evidence,
            )?,
            examined_files: Vec::new(),
            tested_evidence_ids: vec![screenshots[0].id.clone()],
            unexamined_areas: Vec::new(),
            pass: true,
            outcome: Some(crate::harness::prompt_catalog::ReviewOutcomeV1::Pass),
            coverage: vec![CoverageV1 {
                checklist_observation: None,
                requirement: request.requirement_ids[0].clone(),
                status: CoverageStatus::Pass,
                evidence: vec![
                    evidence.actions[0].index.to_string(),
                    screenshots[0].id.clone(),
                ],
            }],
            findings: vec![ReviewFindingV1 {
                id: "unmapped-finding".into(),
                requirement: request.requirement_ids[0].clone(),
                severity: Severity::High,
                kind: FindingKind::SpecMismatch,
                scope: Some(crate::harness::prompt_catalog::FindingScopeV1::Blocking),
                location: "reviewed window".into(),
                location_detail: None,
                evidence: vec!["missing-evidence-reference".into()],
                repro: Some("The visual defect can be reproduced.".into()),
                proposed_correction: "Correct the visual defect.".into(),
                rationale: "The finding cites no observed evidence.".into(),
                affected_requirement_ids: vec![request.requirement_ids[0].clone()],
                suggested_action: Some(ReviewFindingActionV1::Repair),
            }],
            untested: Vec::new(),
        })
    };

    let (result, receipt) = RuntimeQaOrchestrator::new(&store)
        .execute_reviewed(
            QaExecutionContext {
                functional_test_evidence: &[],
                request: &request,
                scenarios: &scenarios,
                authorization: QaTargetAuthorization::Web(&lease),
                driver: &mut driver,
                reviewer_execution_id: &reviewer_run,
                reviewer_session_id: &reviewer_session,
                prompt,
            },
            &mut reviewer,
        )
        .unwrap();

    assert_eq!(result.outcome, QaOutcome::InfrastructureBlocked);
    assert!(receipt.is_none());
    assert!(result.reviewed_screenshot_ids.is_empty());
    assert!(result.review_coverage.is_empty());
    let (_, _, evidence, stored_result) = store.load_run(&request.qa_run_id).unwrap();
    assert_eq!(stored_result, result);
    assert_eq!(evidence.assertions[0].status, QaAssertionStatus::Untested);
    assert!(
        !evidence.assertions[0]
            .observed
            .contains("independent reviewer inspected the redacted screenshot")
    );
    assert!(!evidence.logs.iter().any(|line| {
        line == "independent reviewer inspected screenshot pixels for every visual scenario"
    }));
    assert!(store.load_gate_receipt(&request.qa_run_id).is_err());
}
