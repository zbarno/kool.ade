use super::*;

#[path = "required_source_gate_tests/guarded_macro_tests.rs"]
mod guarded_macro_tests;

#[path = "required_test_calls_gate_tests.rs"]
mod required_test_calls_gate_tests;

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
    let report = |evidence: &[String]| crate::core::implementation::report::Report {
        status: crate::core::implementation::ReportStatus::Complete,
        blocker_disposition: crate::core::implementation::BlockerDisposition::None,
        summary: "Synthetic complete report.".into(),
        acceptance_criteria: evidence
            .iter()
            .cloned()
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
            "direction_item={DECISION_UID}/1 changed-path=src/changed.rs new-test=primary_regression. the regression test covers the production behavior"
        ),
        format!(
            "direction_item={DECISION_UID}/2 `changed-path=src/changed.rs` `new-test=recovery_regression` the second regression test covers recovery behavior"
        ),
    ];
    let mut retained_report = report(&evidence);
    std::fs::write(
        repo.join("src/changed.rs"),
        "#[test]\nfn primary_regression() { assert_eq!(2, 2); }\n#[test]\nfn recovery_regression() { assert_eq!(3, 3); }\n",
    )
    .unwrap();
    let rejected = crate::core::implementation::verification::prepare::attempts::new_rust_test_gate::validate_before_checks(
        &retained_report,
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
            &retained_report,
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
            &retained_report,
            &repair,
            Some(&direction),
            Some(DECISION_UID),
            repo,
            &runner,
        )
        .is_err());
        std::os::unix::fs::symlink(repo.join("src/changed.rs"), &primary).unwrap();
        assert!(crate::core::implementation::verification::prepare::attempts::new_rust_test_gate::validate_before_checks(
            &retained_report,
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
        &retained_report,
        &repair,
        Some(&direction),
        Some(DECISION_UID),
        repo,
        &runner,
    )
    .unwrap()
    .unwrap();
    assert_eq!(citations.len(), 2);
    assert!(evidence[0].contains("new-test=primary_regression."));
    let passing_output = serde_json::json!({
        "command": "cargo test --lib",
        "output": "running 2 tests\ntest primary_regression ... ok\ntest recovery_regression ... ok\ntest result: ok. 2 passed; 0 failed; 0 ignored",
        "error": null,
        "reused": false
    });
    let verified = crate::core::implementation::verification::prepare::attempts::new_rust_test_gate::validate_after_checks(
        Some(citations.as_slice()),
        std::slice::from_ref(&passing_output),
    )
    .unwrap()
    .unwrap();
    crate::core::implementation::verification::prepare::attempts::new_rust_test_gate::attach_verified_commands(
        &mut retained_report,
        Some(&verified),
    )
    .unwrap();
    assert!(
        retained_report.acceptance_criteria[0]
            .evidence
            .starts_with(&format!("{} new-test-command-sha256=", evidence[0]))
    );
    assert!(
        retained_report.acceptance_criteria[1]
            .evidence
            .starts_with(&format!("{} new-test-command-sha256=", evidence[1]))
    );
    assert!(
        retained_report
            .acceptance_criteria
            .iter()
            .all(|criterion| criterion.evidence.contains("new-test-command-sha256="))
    );
    let non_test_claim = serde_json::json!({
        "command": "cargo test --lib",
        "output": "primary_regression passed successfully",
        "error": null,
        "reused": false
    });
    assert!(crate::core::implementation::verification::prepare::attempts::new_rust_test_gate::validate_after_checks(
        Some(citations.as_slice()),
        &[non_test_claim],
    )
    .is_err());
}

/// Production boundary: the existing reviewed-source gate decides whether a
/// selected Rust file contains a production token delta. Parser tests cannot
/// prove this Git-backed boundary still rejects a change consisting only of
/// newly added `#[cfg(test)]` calls. Setup is a small temporary Git fixture;
/// Git only, with no Docker, network, or test command.
#[test]
fn reviewed_source_gate_ignores_only_cfg_test_call_statement_changes() {
    let (fixture, head) = reviewed_fixture();
    let repo = fixture.path();
    let current = repo.join("src/primary.rs");
    std::fs::write(
        &current,
        "pub fn primary() { #[cfg(test)] persist().map_err(|x| { convert(x) })?; }\n",
    )
    .unwrap();
    let runner = runner();
    assert!(!crate::core::implementation::verification::prepare::attempts::verify::new_rust_tests::required_source::changed_from_reviewed(
        repo,
        &runner,
        &head,
        "src/primary.rs",
    ));

    std::fs::write(
        &current,
        "pub fn primary() { #[cfg(test)] persist().map_err(|x| { convert(x) })?; primary_impl(); }\n",
    )
    .unwrap();
    assert!(crate::core::implementation::verification::prepare::attempts::verify::new_rust_tests::required_source::changed_from_reviewed(
        repo,
        &runner,
        &head,
        "src/primary.rs",
    ));
}

/// Production boundary: both complete-report preflight and blocked-report
/// recovery must reject a qualified citation when another changed Rust file,
/// including an integration-test target outside `src/`, adds the same leaf
/// test. Parser tests cannot prove changed-path scanning
/// against the reviewed commit. Setup is a temporary Git fixture; Git only.
#[test]
fn competing_new_test_declarations_across_changed_files_are_rejected() {
    let (fixture, head) = reviewed_fixture();
    let repo = fixture.path();
    let runner = runner();
    std::fs::write(
        repo.join("src/a.rs"),
        "#[test]\nfn regression() { assert_eq!(2, 2); }\n",
    )
    .unwrap();
    std::fs::write(
        repo.join("src/b.rs"),
        "#[test]\nfn second_regression() { assert_eq!(1, 1); }\n",
    )
    .unwrap();
    std::fs::create_dir_all(repo.join("tests")).unwrap();
    std::fs::write(
        repo.join("tests/other.rs"),
        "#[test]\nfn regression() { assert!(true); }\n",
    )
    .unwrap();
    let opted_in_direction = direction(
        "require-new-rust-tests repair-checklist item-1 exercise regression coverage item-2 preserve recovery behavior",
    );
    let evidence = format!(
        "direction_item={DECISION_UID}/1 changed-path=src/a.rs new-test=b::regression independent regression evidence"
    );
    let second_evidence = format!(
        "direction_item={DECISION_UID}/2 changed-path=src/b.rs new-test=second_regression distinct recovery evidence"
    );
    let complete = crate::core::implementation::report::Report {
        status: crate::core::implementation::ReportStatus::Complete,
        blocker_disposition: crate::core::implementation::BlockerDisposition::None,
        summary: "Synthetic complete report.".into(),
        acceptance_criteria: [evidence.clone(), second_evidence.clone()]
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
    let gate_error = crate::core::implementation::verification::prepare::attempts::new_rust_test_gate::validate_before_checks(
        &complete,
        &repair(&head),
        Some(&opted_in_direction),
        Some(DECISION_UID),
        repo,
        &runner,
    )
    .unwrap_err();
    assert!(
        gate_error
            .to_string()
            .contains("another new `regression` test declaration")
    );

    let blocked = blocked_report(&[&evidence, &second_evidence]);
    let diagnostic = blocked_report_diagnostic(
        &blocked,
        Some(&repair(&head)),
        Some("00000000-0000-4000-8000-000000000010"),
        Some(&opted_in_direction),
        Some(DECISION_UID),
        repo,
        &runner,
    )
    .unwrap();
    assert!(diagnostic.contains("also has a new declaration in another changed Rust file"));

    let opted_out = direction(
        "repair-checklist item-1 exercise regression coverage item-2 preserve recovery behavior",
    );
    assert!(crate::core::implementation::verification::prepare::attempts::new_rust_test_gate::validate_before_checks(
        &complete,
        &repair(&head),
        Some(&opted_out),
        Some(DECISION_UID),
        repo,
        &runner,
    )
    .unwrap()
    .is_none());
    assert!(
        blocked_report_diagnostic(
            &blocked,
            Some(&repair(&head)),
            Some("00000000-0000-4000-8000-000000000010"),
            Some(&opted_out),
            Some(DECISION_UID),
            repo,
            &runner,
        )
        .is_none()
    );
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
