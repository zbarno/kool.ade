use super::*;
use sha2::Digest;

fn citation() -> Citation {
    Citation {
        item: 4,
        marker: "direction_item=decision/4".to_owned(),
        test: "accepts_new_value".to_owned(),
        reported_test: "accepts_new_value".to_owned(),
        changed_path: "src/parser.rs".to_owned(),
    }
}

fn evidence(command: &str, output: &str, error: serde_json::Value) -> serde_json::Value {
    serde_json::json!({"command": command, "output": output, "error": error, "reused": false})
}

#[test]
fn accepts_exact_passing_libtest_and_nextest_rows() {
    let libtest = evidence(
        "cargo +1.98.1 test --locked --offline --lib",
        "running 1 test\ntest parser::accepts_new_value ... ok\ntest result: ok. 1 passed; 0 failed; 0 ignored",
        serde_json::Value::Null,
    );
    let nextest = evidence(
        "cargo +1.98.1 nextest run --locked --all-targets --no-fail-fast",
        "PASS [   7.400s] ( 632/4777) crate parser::accepts_new_value\nSummary [  12.0s] 4777 tests run: 4777 passed, 0 skipped",
        serde_json::Value::Null,
    );
    assert!(
        validate_after_checks(Some(&[citation()]), &[libtest])
            .unwrap()
            .is_some()
    );
    assert!(
        validate_after_checks(Some(&[citation()]), &[nextest])
            .unwrap()
            .is_some()
    );
}

#[test]
fn successful_test_binding_retains_the_exact_captured_command_in_report_handoff() {
    let row = evidence(
        "cargo +1.98.1 test --locked --lib",
        "running 1 test\ntest parser::accepts_new_value ... ok\ntest result: ok. 1 passed; 0 failed; 0 ignored",
        serde_json::Value::Null,
    );
    let bindings = validate_after_checks(Some(&[citation()]), &[row])
        .unwrap()
        .unwrap();
    assert_eq!(bindings.len(), 1);
    assert_eq!(bindings[0].marker, "direction_item=decision/4");
    assert_eq!(bindings[0].changed_path, "src/parser.rs");
    assert_eq!(
        bindings[0].command_sha256,
        format!(
            "{:x}",
            sha2::Sha256::digest(b"cargo +1.98.1 test --locked --lib")
        )
    );

    let mut report = crate::core::implementation::report::Report {
        status: crate::core::implementation::report::ReportStatus::Complete,
        blocker_disposition: crate::core::implementation::report::BlockerDisposition::None,
        summary: "complete".into(),
        acceptance_criteria: vec![crate::core::implementation::report::Criterion {
            criterion: "parser criterion".into(),
            evidence: "direction_item=decision/4 changed-path=src/parser.rs new-test=accepts_new_value substantive evidence".into(),
        }],
        verification: vec!["cargo +1.98.1 test --locked --lib".into()],
        remaining: Vec::new(),
        human_choices: Vec::new(),
    };
    attach_verified_commands(&mut report, Some(&bindings)).unwrap();
    assert!(report.acceptance_criteria[0].evidence.contains(&format!(
        "new-test-command-sha256={}",
        bindings[0].command_sha256
    )));
    assert!(attach_verified_commands(&mut report, Some(&bindings)).is_err());
}

#[test]
fn selects_first_successful_matching_command_in_captured_evidence_order() {
    let first = evidence(
        "cargo +1.98.1 test --locked --lib",
        "running 1 test\ntest parser::accepts_new_value ... ok\ntest result: ok. 1 passed; 0 failed; 0 ignored",
        serde_json::Value::Null,
    );
    let second = evidence(
        "cargo +1.98.1 nextest run --locked --all-targets",
        "PASS [ 0.1s] (1/1) crate parser::accepts_new_value\nSummary [ 0.2s] 1 test run: 1 passed, 0 skipped",
        serde_json::Value::Null,
    );
    let bindings = validate_after_checks(Some(&[citation()]), &[first, second])
        .unwrap()
        .unwrap();
    assert_eq!(
        bindings[0].command_sha256,
        format!(
            "{:x}",
            sha2::Sha256::digest(b"cargo +1.98.1 test --locked --lib")
        )
    );
}

#[test]
fn accepts_libtest_summary_before_known_cargo_stderr_trailers() {
    let captured = evidence(
        "cargo +1.98.1 test --locked --lib",
        "running 1 test\ntest parser::accepts_new_value ... ok\ntest result: ok. 1 passed; 0 failed; 0 ignored\n    Finished `test` profile [unoptimized + debuginfo] target(s) in 0.12s\n     Running unittests src/lib.rs (target/debug/deps/koolade-0123456789abcdef)",
        serde_json::Value::Null,
    );
    assert!(
        validate_after_checks(Some(&[citation()]), &[captured])
            .unwrap()
            .is_some()
    );
}

#[test]
fn rejects_reported_names_without_a_real_successful_test_row() {
    let cases = [
        (
            "cargo +1.98.1 test --lib",
            "test result: ok. 1 passed; 0 failed; parser::accepts_new_value",
        ),
        (
            "cargo +1.98.1 test --lib",
            "test parser::accepts_new_value_extra ... ok",
        ),
        (
            "cargo +1.98.1 test --doc",
            "test parser::accepts_new_value ... ok",
        ),
        (
            "cargo +1.98.1 nextest run --all-targets",
            "PASS [ 0.1s] (0/0) crate parser::accepts_new_value",
        ),
        (
            "cargo +1.98.1 nextest run --all-targets",
            "SKIP [ 0.1s] (1/1) crate parser::accepts_new_value",
        ),
    ];
    for (command, output) in cases {
        let row = evidence(command, output, serde_json::Value::Null);
        assert!(validate_after_checks(Some(&[citation()]), &[row]).is_err());
    }
}

#[test]
fn rejects_provider_claims_failed_runs_and_non_test_commands() {
    let claims = evidence(
        "cargo +1.98.1 test --lib",
        "The test parser::accepts_new_value passed successfully.",
        serde_json::Value::Null,
    );
    let failed = evidence(
        "cargo +1.98.1 test --lib",
        "test parser::accepts_new_value ... FAILED",
        serde_json::Value::Null,
    );
    let check = evidence(
        "cargo +1.98.1 check --tests",
        "test parser::accepts_new_value ... ok",
        serde_json::Value::Null,
    );
    let error = evidence(
        "cargo +1.98.1 test --lib",
        "test parser::accepts_new_value ... ok",
        serde_json::json!("execution failed"),
    );
    for row in [claims, failed, check, error] {
        assert!(validate_after_checks(Some(&[citation()]), &[row]).is_err());
    }
}

#[test]
fn counts_only_positive_real_test_rows_and_exact_rust_path_segments() {
    assert!(output::output_proves_test(
        "test parser::accepts_new_value ... ok",
        false,
        "accepts_new_value"
    ));
    assert!(!output::output_proves_test(
        "test parser::accepts_new_value_extra ... ok",
        false,
        "accepts_new_value"
    ));
    assert!(output::output_proves_test(
        "PASS [ 0.01s] (1/1) crate parser::accepts_new_value",
        true,
        "accepts_new_value"
    ));
    assert!(!output::output_proves_test(
        "PASS [ 0.01s] (0/1) crate parser::accepts_new_value",
        true,
        "accepts_new_value"
    ));
}

#[test]
fn qualified_citations_match_exact_modules_and_leaf_citations_must_be_unambiguous() {
    let one_module = "test repair::loads_state ... ok";
    let other_module = "test storage::loads_state ... ok";
    assert!(output::output_proves_test(
        one_module,
        false,
        "repair::loads_state"
    ));
    assert!(!output::output_proves_test(
        other_module,
        false,
        "repair::loads_state"
    ));
    assert!(output::output_proves_test(one_module, false, "loads_state"));
    assert!(!output::output_proves_test(
        &format!("{one_module}\n{other_module}"),
        false,
        "loads_state"
    ));
}

#[test]
fn qualified_citation_requires_an_exact_qualified_passing_row() {
    let cited = Citation {
        reported_test: "repair::loads_state".into(),
        ..citation()
    };
    let exact = evidence(
        "cargo +1.98.1 test --lib",
        "test repair::loads_state ... ok\ntest result: ok. 1 passed; 0 failed; 0 ignored",
        serde_json::Value::Null,
    );
    let wrong_module = evidence(
        "cargo +1.98.1 test --lib",
        "test storage::loads_state ... ok\ntest result: ok. 1 passed; 0 failed; 0 ignored",
        serde_json::Value::Null,
    );
    assert!(
        validate_after_checks(Some(std::slice::from_ref(&cited)), &[exact])
            .unwrap()
            .is_some()
    );
    assert!(validate_after_checks(Some(&[cited]), &[wrong_module]).is_err());
}

#[test]
fn checklist_gate_selects_only_leading_direction_rows() {
    assert_eq!(
        leading_checklist_marker(
            "direction_item=decision/4 changed-path=src/one.rs new-test=one_test substantive proof"
        ),
        Some("direction_item=decision/4")
    );
    assert_eq!(
        leading_checklist_marker("work_id=other-ticket Separate assigned finding evidence."),
        None
    );
    assert_eq!(
        leading_checklist_marker("Other ticket acceptance criterion has its own proof."),
        None
    );
    assert_eq!(
        leading_checklist_marker("direction_item=decision/999 fake checklist marker"),
        Some("direction_item=decision/999")
    );
}

#[test]
fn rejects_provider_supplied_reserved_command_binding_claims() {
    assert!(has_reserved_command_binding(
        "direction_item=decision/4 provider note new-test-command-sha256=deadbeef"
    ));
    assert!(!has_reserved_command_binding(
        "direction_item=decision/4 changed-path=src/a.rs new-test=check_behavior"
    ));
}

#[test]
fn unopted_tasks_skip_the_new_test_output_gate() {
    assert!(validate_after_checks(None, &[]).unwrap().is_none());
}

#[test]
fn accepts_realistic_indented_summaries_and_unrelated_skips() {
    let nextest = evidence(
        "cargo +1.98.1 nextest run --locked --all-targets --no-fail-fast",
        "        PASS [   0.014s] (   1/4777) koolade app::foo::accepts_new_value\n     SKIP [   0.010s] (   2/4777) koolade app::foo::unrelated_ignored_test\n     Summary [ 495.326s] 4777 tests run: 4777 passed, 36 skipped",
        serde_json::Value::Null,
    );
    let cargo_test = evidence(
        "cargo +1.98.1 test --locked --all-targets",
        "test app::accepts_new_value ... ok\ntest result: ok. 74 passed; 0 failed; 0 ignored; 0 measured; 4688 filtered out; finished in 57.87s",
        serde_json::Value::Null,
    );
    assert!(
        validate_after_checks(Some(&[citation()]), &[nextest])
            .unwrap()
            .is_some()
    );
    assert!(
        validate_after_checks(Some(&[citation()]), &[cargo_test])
            .unwrap()
            .is_some()
    );
}

#[test]
fn rejects_prefix_module_name_nonterminal_summary_and_truncated_output() {
    assert!(!output::output_proves_test(
        "test app::accepts_new_value_extra ... ok",
        false,
        "accepts_new_value"
    ));
    assert!(!output::output_proves_test(
        "        PASS [   0.014s] (   1/4777) koolade app::accepts_new_value_extra",
        true,
        "accepts_new_value"
    ));
    for output in [
        "test app::accepts_new_value ... ok\ntest result: ok. 74 passed; 0 failed; 0 ignored\nextra trailing output",
        "test app::accepts_new_value ... ok\ntest result: ok. 74 passed; 0 failed; 0 ignored\n[…truncated…]",
        "test app::accepts_new_value ... ok\ntest result: ok. 74 passed; 0 failed; 0 ignored\n[earlier verification output omitted]",
        "        PASS [   0.014s] (   1/4777) koolade app::accepts_new_value\n     Summary [ 495.326s] 4777 tests run: 4777 passed, 0 skipped\n[…truncated…]",
    ] {
        let command = if output.contains("Summary [") {
            "cargo +1.98.1 nextest run --all-targets"
        } else {
            "cargo +1.98.1 test --all-targets"
        };
        let row = evidence(command, output, serde_json::Value::Null);
        assert!(validate_after_checks(Some(&[citation()]), &[row]).is_err());
    }
}
