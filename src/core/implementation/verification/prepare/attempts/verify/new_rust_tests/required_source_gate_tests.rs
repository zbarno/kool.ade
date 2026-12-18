use super::*;

/// Production boundary: the app-owned complete-report preflight checks the
/// operator-selected source against the reviewed commit before verification
/// planning. Parser tests cannot prove that a changed test file fails to stand
/// in for an unchanged production file. Setup is a temporary Git fixture;
/// Git is the only external dependency, with no Docker, network, or test run.
#[test]
fn complete_report_preflight_requires_item_selected_production_source_change() {
    let (fixture, head) = reviewed_fixture();
    let repo = fixture.path();
    let runner = runner();
    let repair = repair(&head);
    let direction = direction(
        "require-new-rust-tests repair-checklist item-1 require-source-change=src/primary.rs item-2 preserve recovery behavior",
    );
    let report = |evidence: [String; 2]| crate::core::implementation::report::Report {
        status: crate::core::implementation::ReportStatus::Complete,
        blocker_disposition: crate::core::implementation::BlockerDisposition::None,
        summary: "Synthetic complete report.".into(),
        acceptance_criteria: evidence
            .into_iter()
            .map(|evidence| crate::core::implementation::report::Criterion {
                criterion: "Synthetic checklist item".into(),
                evidence,
            })
            .collect(),
        verification: vec!["cargo test --locked --lib".into()],
        remaining: Vec::new(),
        human_choices: Vec::new(),
    };
    let evidence = [
        format!(
            "direction_item={DECISION_UID}/1 changed-path=src/changed.rs new-test=primary_regression the regression test covers the production behavior"
        ),
        format!(
            "direction_item={DECISION_UID}/2 changed-path=src/changed.rs new-test=recovery_regression the second regression test covers recovery behavior"
        ),
    ];
    std::fs::write(
        repo.join("src/changed.rs"),
        "#[test]\nfn primary_regression() { assert_eq!(2, 2); }\n#[test]\nfn recovery_regression() { assert_eq!(3, 3); }\n",
    )
    .unwrap();
    let rejected = crate::core::implementation::verification::prepare::attempts::new_rust_test_gate::validate_before_checks(
        &report(evidence.clone()),
        &repair,
        Some(&direction),
        Some(DECISION_UID),
        repo,
        &runner,
    )
    .unwrap_err();
    assert!(rejected
        .downcast_ref::<crate::core::implementation::verification::prepare::attempts::verify::evidence::ChecklistMarkerRejection>()
        .is_some());

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let primary = repo.join("src/primary.rs");
        let original_mode = std::fs::metadata(&primary).unwrap().permissions().mode();
        std::fs::set_permissions(
            &primary,
            std::fs::Permissions::from_mode(original_mode | 0o100),
        )
        .unwrap();
        assert!(crate::core::implementation::verification::prepare::attempts::new_rust_test_gate::validate_before_checks(
            &report(evidence.clone()),
            &repair,
            Some(&direction),
            Some(DECISION_UID),
            repo,
            &runner,
        )
        .is_err());
        std::fs::set_permissions(&primary, std::fs::Permissions::from_mode(original_mode)).unwrap();
        std::fs::remove_file(&primary).unwrap();
        assert!(crate::core::implementation::verification::prepare::attempts::new_rust_test_gate::validate_before_checks(
            &report(evidence.clone()),
            &repair,
            Some(&direction),
            Some(DECISION_UID),
            repo,
            &runner,
        )
        .is_err());
        std::os::unix::fs::symlink(repo.join("src/changed.rs"), &primary).unwrap();
        assert!(crate::core::implementation::verification::prepare::attempts::new_rust_test_gate::validate_before_checks(
            &report(evidence.clone()),
            &repair,
            Some(&direction),
            Some(DECISION_UID),
            repo,
            &runner,
        )
        .is_err());
        std::fs::remove_file(&primary).unwrap();
    }

    std::fs::write(repo.join("src/primary.rs"), "pub fn primary() { 2 + 2; }\n").unwrap();
    let citations = crate::core::implementation::verification::prepare::attempts::new_rust_test_gate::validate_before_checks(
        &report(evidence),
        &repair,
        Some(&direction),
        Some(DECISION_UID),
        repo,
        &runner,
    )
    .unwrap()
    .unwrap();
    assert_eq!(citations.len(), 2);
}

#[test]
fn invalid_or_duplicate_source_change_markers_are_typed_preflight_rejections() {
    let (fixture, head) = reviewed_fixture();
    let report = blocked_report(&[]);
    for text in [
        "require-new-rust-tests repair-checklist item-1 require-source-change=src/../secret.rs item-2 recovery",
        "require-new-rust-tests repair-checklist item-1 require-source-change=src/primary.rs require-source-change=src/primary.rs item-2 recovery",
        "require-new-rust-tests repair-checklist require-source-change=src/primary.rs item-1 primary item-2 recovery",
        "require-new-rust-tests repair-checklist item-1 require-source-change=src/tests/case.rs item-2 recovery",
    ] {
        let error = crate::core::implementation::verification::prepare::attempts::new_rust_test_gate::validate_before_checks(
            &report,
            &repair(&head),
            Some(&direction(text)),
            Some(DECISION_UID),
            fixture.path(),
            &runner(),
        )
        .unwrap_err();
        assert!(error
            .downcast_ref::<crate::core::implementation::verification::prepare::attempts::verify::evidence::ChecklistMarkerRejection>()
            .is_some());
    }
}
