use super::*;

#[test]
fn a_visual_pass_without_screenshot_inspection_stays_incomplete() {
    let (result, receipt, store, _temp, run_id) =
        run_visual_review(1, 1, 0, QaAssertionStatus::Untested);
    assert_eq!(result.outcome, QaOutcome::Incomplete);
    assert!(receipt.is_none());
    assert_eq!(
        result.coverage.requirements[0].status,
        crate::runtime_qa::QaCoverageStatus::Untested
    );
    assert_eq!(
        result.review_coverage[0].status,
        crate::runtime_qa::QaReviewCoverageStatusV1::Untested
    );
    let (_, _, evidence, _) = store.load_run(&run_id).unwrap();
    assert!(evidence.logs.iter().any(|line| {
        line == "some visual expectations lack cited, reviewer-inspected screenshot evidence"
    }));
}

/// Production boundary: reviewer coverage must remain untested unless every
/// visual scenario's screenshot was audited before the lifecycle gate is built.
/// A pure helper test cannot prove that incomplete visual review with otherwise
/// passing driver assertions yields no gate receipt. This is an in-process
/// orchestration test with a temporary store; it needs no Docker, SSH, network,
/// provider credentials, or browser and has low setup cost.
#[test]
fn visual_requirement_pass_requires_inspecting_each_scenario_screenshot() {
    let (complete, receipt, _, _temp, _) = run_visual_review(2, 2, 2, QaAssertionStatus::Untested);
    assert_eq!(complete.outcome, QaOutcome::Pass);
    assert_eq!(
        receipt.unwrap().decision,
        crate::core::lifecycle::GateDecision::Approved
    );

    let (partial, receipt, store, _temp, run_id) =
        run_visual_review(2, 1, 1, QaAssertionStatus::Passed);
    assert_eq!(partial.outcome, QaOutcome::Incomplete);
    assert!(receipt.is_none());
    assert_eq!(
        partial.coverage.requirements[0].status,
        crate::runtime_qa::QaCoverageStatus::Untested
    );
    assert_eq!(
        partial.review_coverage[0].status,
        crate::runtime_qa::QaReviewCoverageStatusV1::Untested
    );
    assert_eq!(partial.reviewed_screenshot_ids.len(), 1);
    assert_eq!(store.load_run(&run_id).unwrap().3, partial);
}

/// Production boundary: exact untested criterion IDs with observed references
/// must preserve screenshot inspection audit and produce an incomplete QA
/// result. A helper-only test cannot prove the orchestrator persists both; this
/// uses its in-memory store and fake driver/reviewer, with no external services.
#[test]
fn exact_untested_requirement_with_observed_evidence_stays_incomplete() {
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
        assert!(image::load_from_memory(&screenshots[0].bytes).is_ok());
        let screenshot_id = screenshots[0].id.clone();
        Ok(ReviewVerdictV1 {
            subject_hash: crate::runtime_qa::qa_review_subject_sha256(
                &request, candidate, evidence,
            )?,
            examined_files: Vec::new(),
            tested_evidence_ids: vec![screenshot_id.clone()],
            unexamined_areas: vec!["functional state transition".into()],
            pass: false,
            outcome: Some(crate::harness::prompt_catalog::ReviewOutcomeV1::ReviewUnable),
            coverage: vec![CoverageV1 {
                checklist_observation: None,
                requirement: request.requirement_ids[0].clone(),
                status: CoverageStatus::Untested,
                evidence: vec![evidence.actions[0].index.to_string(), screenshot_id],
            }],
            findings: Vec::new(),
            untested: vec![request.requirement_ids[0].clone()],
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

    assert_eq!(result.outcome, QaOutcome::Incomplete);
    assert!(receipt.is_none());
    assert_eq!(result.reviewed_screenshot_ids.len(), 1);
    assert_eq!(
        result.review_coverage[0].requirement_id,
        request.requirement_ids[0]
    );
    assert_eq!(
        result.review_coverage[0].status,
        crate::runtime_qa::QaReviewCoverageStatusV1::Untested
    );
    let (_, _, evidence, stored) = store.load_run(&request.qa_run_id).unwrap();
    assert_eq!(stored, result);
    assert_eq!(evidence.assertions[0].status, QaAssertionStatus::Untested);
}
