use crate::app::root::plan_review::verdict::{sanitize_verdict, unable_verdict};

#[test]
fn reviewer_panic_is_converted_to_a_retryable_execution_error() {
    let result = crate::app::root::plan_review::verdict::catch_execution_panic::<()>(|| {
        panic!("reviewer crashed")
    });
    assert_eq!(
        result.unwrap_err(),
        "independent reviewer execution panicked"
    );
}

#[test]
fn disconnected_review_worker_surfaces_an_error_instead_of_staying_busy() {
    let (sender, receiver) = std::sync::mpsc::channel();
    drop(sender);
    let review = super::PlanReview {
        result: receiver,
        cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
    };
    let Some(Err(error)) = review.take_result() else {
        panic!("disconnected worker must surface an error")
    };
    assert_eq!(error, "independent plan review worker ended unexpectedly");
}

#[test]
fn reviewer_failure_becomes_a_complete_sanitized_review_unable_verdict() {
    let verdict = unable_verdict(
        &"a".repeat(64),
        &["REQ-001".into(), "REQ-002".into()],
        "plan:snapshot-1",
        "The reviewer tool is unavailable.",
    );
    assert_eq!(
        verdict.outcome,
        Some(crate::harness::prompt_catalog::ReviewOutcomeV1::ReviewUnable)
    );
    assert!(!verdict.pass);
    assert!(verdict.findings.is_empty());
    assert_eq!(
        verdict
            .coverage
            .iter()
            .map(|coverage| coverage.requirement.as_str())
            .collect::<Vec<_>>(),
        ["REQ-001", "REQ-002"]
    );
    assert!(verdict.coverage.iter().all(|coverage| {
        matches!(
            coverage.status,
            crate::harness::prompt_catalog::CoverageStatus::Untested
        ) && coverage.evidence == ["plan:snapshot-1"]
    }));
    assert!(
        verdict
            .untested
            .iter()
            .all(|limitation| !limitation.contains("/home/") && !limitation.contains("/mnt/"))
    );
}

#[test]
fn persisted_finding_text_is_bounded_and_local_paths_are_redacted() {
    let mut verdict = unable_verdict(
        &"b".repeat(64),
        &["REQ-001".into()],
        "plan:snapshot-2",
        "Review incomplete.",
    );
    verdict
        .findings
        .push(crate::harness::prompt_catalog::ReviewFindingV1 {
            id: "F-1".into(),
            requirement: "REQ-001".into(),
            location_detail: None,
            rationale: String::new(),
            affected_requirement_ids: Vec::new(),
            suggested_action: None,
            severity: crate::harness::prompt_catalog::Severity::High,
            kind: crate::harness::prompt_catalog::FindingKind::Requirements,
            scope: None,
            location: "inspect /home/example/private-file.rs for context".into(),
            evidence: vec!["plan:snapshot-2".into()],
            repro: Some("Open C:\\Users\\example\\private-file.rs".into()),
            proposed_correction: "x".repeat(5000),
        });
    let sanitized = sanitize_verdict(verdict);
    assert_eq!(
        sanitized.findings[0].location,
        "inspect [local path] for context"
    );
    assert_eq!(
        sanitized.findings[0].repro.as_deref(),
        Some("Open [local path]")
    );
    assert_eq!(
        sanitized.findings[0].proposed_correction.chars().count(),
        4096
    );
}

#[test]
fn reviewer_diagnostics_distinguish_provider_failure_from_rejected_evidence() {
    use super::verdict::{provider_failure, validation_failure};
    let private = "private fixture message";
    let provider = provider_failure(crate::error::AppError::HarnessFailed {
        reason: private.into(),
        stderr_tail: private.into(),
    });
    let schema = validation_failure(format!("unknown field {private}"));
    let evidence = validation_failure(
        "output cites evidence absent from the application evidence manifest".into(),
    );
    assert!(provider.contains("before a verdict"));
    assert!(schema.contains("schema"));
    assert!(evidence.contains("evidence manifest"));
    for reason in [provider, schema, evidence] {
        let verdict = unable_verdict(&"a".repeat(64), &["REQ-1".into()], "plan:fixture", &reason);
        assert_eq!(verdict.untested, [reason]);
        assert!(!verdict.untested[0].contains(private));
        assert!(!verdict.pass);
    }
}

#[test]
fn persisted_review_recovery_preserves_receipt_and_rejects_stale_or_changed_state() {
    use crate::core::lifecycle::plan_snapshot::{plan_review_receipt, plan_review_verdict};

    let _shield = crate::core::gitops::test_support::shield("plan-review-unit-recovery");
    let (mut app, root, _) = crate::app::root::feature_approval_test_support::setup();
    crate::app::root::feature_approval_test_support::record_test_plan_review(
        &mut app,
        "CHG-004",
        crate::core::lifecycle::GateDecision::Approved,
    );

    let crate::app::root::Screen::Connected(project) = &app.screen else {
        panic!("approval fixture remains connected")
    };
    let original = super::prepare::recover_persisted_review(project, "CHG-004")
        .unwrap()
        .expect("persisted approved review is recoverable");
    let revision = original.recovery_revision.clone().unwrap();
    let markdown = project
        .state
        .active_features
        .iter()
        .find(|(id, _)| id == "CHG-004")
        .unwrap()
        .1
        .as_str();
    let identity = crate::domain::ArtifactIdentity::from_markdown(markdown)
        .unwrap()
        .unwrap();
    let snapshot = crate::core::lifecycle::plan_snapshot::from_feature_with_author(
        &project.state.planning_store,
        "CHG-004",
        &identity,
        markdown,
        &crate::core::workflow::feature_contract(markdown),
    )
    .unwrap();
    let receipt_before = plan_review_receipt(&project.state.planning_store, &snapshot)
        .unwrap()
        .unwrap();
    let verdict_before = plan_review_verdict(&project.state.planning_store, &snapshot)
        .unwrap()
        .unwrap();

    assert_eq!(original.persisted_receipt.as_ref(), Some(&receipt_before));
    assert_eq!(original.verdict, verdict_before);
    assert_eq!(
        super::recovery::validate_persisted_review(project, &original, &revision).unwrap(),
        revision
    );
    assert_eq!(
        plan_review_receipt(&project.state.planning_store, &snapshot).unwrap(),
        Some(receipt_before.clone()),
        "recovery does not replace the original receipt UID or timestamp"
    );
    assert!(
        super::recovery::validate_persisted_review(project, &original, "stale-revision").is_err()
    );

    let mut changed = original;
    changed.persisted_receipt.as_mut().unwrap().receipt_uid =
        "00000000-0000-4000-8000-000000000099".into();
    assert!(super::recovery::validate_persisted_review(project, &changed, &revision).is_err());

    drop(app);
    crate::app::root::feature_approval_test_support::remove_fixture_root(&root);
}
