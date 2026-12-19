use super::*;

/// Production boundary: complete-report preflight checks each required direct
/// call and assertion before verification commands run. Parser tests cannot
/// prove the exact reviewed-head and newly-added-test binding. Setup is a
/// low-cost temporary local Git fixture; Git is the only external dependency,
/// with no Docker or network.
#[test]
fn complete_report_preflight_requires_designated_calls_and_assertion() {
    let (fixture, head) = reviewed_fixture();
    let repo = fixture.path();
    let runner = runner();
    let repair = repair(&head);
    let direction = direction(
        "require-new-rust-tests repair-checklist item-1 require-test-calls=load_state,save_state item-2 preserve recovery",
    );
    let report = || {
        crate::core::implementation::report::Report {
        status: crate::core::implementation::ReportStatus::Complete,
        blocker_disposition: crate::core::implementation::BlockerDisposition::None,
        summary: "Synthetic complete report.".into(),
        acceptance_criteria: [
            format!(
                "direction_item={DECISION_UID}/1 changed-path=src/calls.rs new-test=call_regression the test proves designated recovery behavior"
            ),
            format!(
                "direction_item={DECISION_UID}/2 changed-path=src/calls.rs new-test=other_regression the test preserves existing recovery behavior"
            ),
        ]
        .into_iter()
        .map(|evidence| crate::core::implementation::report::Criterion {
            criterion: "Synthetic checklist item".into(),
            evidence,
        })
        .collect(),
        verification: vec!["cargo test --locked --all-targets".into()],
        remaining: Vec::new(),
        human_choices: Vec::new(),
    }
    };
    let source = |body: &str| {
        format!(
            "#[test]\nfn call_regression() {{ {body} }}\n#[test]\nfn other_regression() {{ assert!(true); }}\n"
        )
    };
    std::fs::write(
        repo.join("src/calls.rs"),
        source("let state = load_state(); let saved = save_state(state); assert_eq!(saved, 1);"),
    )
    .unwrap();
    assert!(crate::core::implementation::verification::prepare::attempts::new_rust_test_gate::validate_before_checks(
        &report(), &repair, Some(&direction), Some(DECISION_UID), repo, &runner,
    )
    .unwrap()
    .is_some());

    std::fs::write(
        repo.join("src/calls.rs"),
        source("// load_state(); save_state();\nlet note = \"load_state(); save_state()\"; assert_eq!(1, 1);"),
    )
    .unwrap();
    let error = crate::core::implementation::verification::prepare::attempts::new_rust_test_gate::validate_before_checks(
        &report(), &repair, Some(&direction), Some(DECISION_UID), repo, &runner,
    )
    .unwrap_err();
    let message = error.to_string();
    assert!(message.contains("missing direct calls to load_state, save_state"));
    assert!(!message.contains("missing an assertion macro"));

    std::fs::write(
        repo.join("src/calls.rs"),
        source("let state = load_state(); let _ = save_state(state);"),
    )
    .unwrap();
    let error = crate::core::implementation::verification::prepare::attempts::new_rust_test_gate::validate_before_checks(
        &report(), &repair, Some(&direction), Some(DECISION_UID), repo, &runner,
    )
    .unwrap_err();
    assert!(error.to_string().contains("missing an assertion macro"));
}

/// Production boundary: the machine-repair correction diagnostic reports
/// missing per-item call and assertion evidence. Parser tests cannot prove
/// that blocked-report routing retains the correction feedback. Setup is a
/// low-cost temporary local Git fixture; no Docker or network is needed.
#[test]
fn blocked_report_recovery_names_missing_calls_and_assertions_per_item() {
    let (fixture, head) = reviewed_fixture();
    let repo = fixture.path();
    std::fs::write(
        repo.join("src/calls.rs"),
        "#[test]\nfn call_regression() { load_state(); }\n",
    )
    .unwrap();
    let direction = direction(
        "require-new-rust-tests repair-checklist item-1 require-test-calls=load_state,save_state item-2 preserve recovery",
    );
    let evidence = format!(
        "direction_item={DECISION_UID}/1 changed-path=src/calls.rs new-test=call_regression this test covers the required recovery path"
    );
    let report = blocked_report(&[&evidence]);
    let diagnostic = blocked_report_diagnostic(
        &report,
        Some(&repair(&head)),
        Some("00000000-0000-4000-8000-000000000010"),
        Some(&direction),
        Some(DECISION_UID),
        repo,
        &runner(),
    )
    .unwrap();
    assert!(diagnostic.contains("Item 1: required test evidence is missing direct calls to save_state and an assertion macro."));
}
