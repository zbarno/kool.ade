use super::*;

/// Production boundary: a mixed requirement can pass only when its matching
/// test receipt is cited and its visual screenshot is inspected. The in-process
/// orchestration path verifies subject hashing and gate persistence without
/// Docker, SSH, network, credentials, or browser services.
#[test]
fn mixed_visual_functional_requirement_uses_both_bound_evidence_sources() {
    let (result, receipt, store, _temp, run_id) = run_visual_review_with_test_evidence(
        1,
        1,
        1,
        QaAssertionStatus::Untested,
        true,
        Vec::new(),
    );

    assert_eq!(result.outcome, QaOutcome::Pass);
    assert_eq!(result.reviewed_screenshot_ids.len(), 1);
    assert_eq!(
        result.review_coverage[0].status,
        crate::runtime_qa::QaReviewCoverageStatusV1::Pass
    );
    assert_eq!(
        receipt.unwrap().decision,
        crate::core::lifecycle::GateDecision::Approved
    );
    let (stored_request, stored_scenarios, evidence, stored) = store.load_run(&run_id).unwrap();
    assert_eq!(stored, result);
    assert_eq!(evidence.functional_test_evidence.len(), 1);
    assert_eq!(evidence.assertions[0].status, QaAssertionStatus::Passed);
    let mixed_refs = &stored.review_coverage[0].evidence_refs;
    assert!(
        mixed_refs
            .iter()
            .any(|reference| { reference == &evidence.functional_test_evidence[0].evidence_id() })
    );
    assert!(mixed_refs.iter().any(|reference| {
        evidence.screenshots.iter().any(|screenshot| {
            reference == &screenshot.id
                && mixed_refs.contains(&screenshot.source_action.to_string())
        })
    }));
    crate::runtime_qa::validate_report(&stored_request, &stored_scenarios, &evidence, &stored)
        .unwrap();

    let mut unknown_receipt = stored.clone();
    unknown_receipt.review_coverage[0]
        .evidence_refs
        .push(format!("functional-test-{}", uuid::Uuid::new_v4()));
    assert!(
        crate::runtime_qa::validate_report(
            &stored_request,
            &stored_scenarios,
            &evidence,
            &unknown_receipt,
        )
        .is_err()
    );

    let mut functional_only = stored.clone();
    functional_only.review_coverage[0].evidence_refs =
        vec![evidence.functional_test_evidence[0].evidence_id()];
    assert!(
        crate::runtime_qa::validate_report(
            &stored_request,
            &stored_scenarios,
            &evidence,
            &functional_only,
        )
        .is_err()
    );
}

#[test]
fn unexamined_areas_prevent_pass_even_with_test_and_screenshot_evidence() {
    let (result, receipt, _, _temp, _) = run_visual_review_with_test_evidence(
        1,
        1,
        1,
        QaAssertionStatus::Untested,
        true,
        vec!["keyboard navigation".into()],
    );

    assert_eq!(result.outcome, QaOutcome::Incomplete);
    assert!(receipt.is_none());
}
