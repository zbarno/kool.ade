use super::super::BoundaryAccess;
use crate::harness::AppOwnedFullSuiteGate;
use serde_json::Value;

pub(super) fn defer(
    access: BoundaryAccess,
    command: &str,
    confirmed_app_owned_gates: &[AppOwnedFullSuiteGate],
    diagnostic: Option<&Value>,
) -> Option<String> {
    if access == BoundaryAccess::Implementation
        && !valid_diagnostic(diagnostic)
        && let Some(base) = command.strip_suffix(" -- --exact")
        && is_unbounded_exact_library_test_base(base)
    {
        return Some(format!(
            "Not executed by Kool.ad/e: this exact-filter libtest command bypasses the bounded Rust build configuration and can create an unbounded workspace target, causing a no-space stage-out failure. Rust test filters normally match substrings; `--exact` requires the full test name. Run this canonical focused test as a standalone command to verify the named test ran:\n`{base}`\nTo intentionally run exact-name diagnosis, retry with `full_suite_diagnostic` containing `kind`, `reference`, and `question`."
        ));
    }
    let gate = AppOwnedFullSuiteGate::from_command(command.trim())?;
    if access != BoundaryAccess::Implementation
        || !confirmed_app_owned_gates.contains(&gate)
        || valid_diagnostic(diagnostic)
    {
        return None;
    }
    Some("Deferred by Kool.ad/e: this canonical full Rust suite command was not executed during the implementation worker session because the application runs it during final verification. This is not a test result and does not establish success or failure. Run a focused test for the changed behavior instead. To run the full suite for a specific failure diagnosis or exact task requirement, retry with `full_suite_diagnostic` containing `kind` (`failure_diagnosis` or `task_requirement`), `reference`, and `question`.".into())
}

fn is_unbounded_exact_library_test_base(base: &str) -> bool {
    crate::execution::docker::sandbox::is_report_offline_rust_command(base)
        && base.split_ascii_whitespace().any(|token| token == "--lib")
}

fn valid_diagnostic(value: Option<&Value>) -> bool {
    let Some(object) = value.and_then(Value::as_object) else {
        return false;
    };
    let Some(kind) = object.get("kind").and_then(Value::as_str) else {
        return false;
    };
    let has_reference = object
        .get("reference")
        .and_then(Value::as_str)
        .is_some_and(|value| !value.trim().is_empty() && value.len() <= 512);
    let has_question = object
        .get("question")
        .and_then(Value::as_str)
        .is_some_and(|value| !value.trim().is_empty() && value.len() <= 512);
    object.len() == 3
        && matches!(kind, "failure_diagnosis" | "task_requirement")
        && has_reference
        && has_question
}

#[cfg(test)]
mod tests {
    use super::defer;
    use crate::harness::{AppOwnedFullSuiteGate, execution_security::mcp_server::BoundaryAccess};
    use serde_json::json;

    const FULL_SUITE: &str = "cargo +1.98.1 nextest run --locked --all-targets --no-fail-fast";

    #[test]
    fn defers_only_canonical_full_suites_on_the_implementation_route() {
        let confirmed = vec![AppOwnedFullSuiteGate::NextestLockedAllTargets];
        let deferred = defer(BoundaryAccess::Implementation, FULL_SUITE, &confirmed, None).unwrap();
        assert!(deferred.contains("was not executed"));
        assert!(deferred.contains("not a test result"));
        assert!(deferred.contains("Run a focused test"));

        assert!(defer(BoundaryAccess::ReadOnly, FULL_SUITE, &confirmed, None).is_none());
        assert!(defer(BoundaryAccess::Implementation, FULL_SUITE, &[], None).is_none());
        for other_project_or_focused_command in [
            "cargo +1.98.1 nextest run --locked --lib parser::accepts_token",
            "cargo test --all-targets",
            "cargo +1.98.1 test --locked --lib parser::accepts_token",
            "pytest -q",
        ] {
            assert!(
                defer(
                    BoundaryAccess::Implementation,
                    other_project_or_focused_command,
                    &confirmed,
                    None
                )
                .is_none(),
                "unexpectedly deferred {other_project_or_focused_command}"
            );
        }
    }

    #[test]
    fn structured_justification_preserves_full_suite_diagnostics() {
        let diagnostic = json!({
            "kind": "failure_diagnosis",
            "reference": "focused parser test fails on the approved branch",
            "question": "Does another target reproduce the parser regression?"
        });
        assert!(
            defer(
                BoundaryAccess::Implementation,
                FULL_SUITE,
                &[AppOwnedFullSuiteGate::NextestLockedAllTargets],
                Some(&diagnostic)
            )
            .is_none()
        );

        for incomplete in [
            json!({"kind":"failure_diagnosis", "reference":"test failure"}),
            json!({"kind":"unrecognized", "reference":"task", "question":"why"}),
            json!({"kind":"task_requirement", "reference":"  ", "question":"why"}),
            json!({"kind":"task_requirement", "reference":"AC-1", "question":"why", "extra":true}),
        ] {
            assert!(
                defer(
                    BoundaryAccess::Implementation,
                    FULL_SUITE,
                    &[AppOwnedFullSuiteGate::NextestLockedAllTargets],
                    Some(&incomplete)
                )
                .is_some()
            );
        }
    }

    #[test]
    fn defers_only_canonical_exact_library_tests_on_implementation_route() {
        let cases = [
            (
                "cargo +1.98.1 test --locked --offline --lib parser::accepts_token -- --exact",
                "cargo +1.98.1 test --locked --offline --lib parser::accepts_token",
            ),
            (
                "cargo test --locked --offline --lib parser::accepts_token -- --exact",
                "cargo test --locked --offline --lib parser::accepts_token",
            ),
        ];
        for (command, canonical) in cases {
            let deferred = defer(BoundaryAccess::Implementation, command, &[], None).unwrap();
            assert!(deferred.contains("Not executed"));
            assert!(deferred.contains("filters normally match substrings"));
            assert!(deferred.contains(&format!("`{canonical}`")));
            assert!(deferred.contains("named test ran"));
        }

        assert!(defer(BoundaryAccess::ReadOnly, cases[0].0, &[], None).is_none());
        assert!(defer(BoundaryAccess::InvestigationBroker, cases[0].0, &[], None).is_none());
        for variant in [
            "cargo +1.98.1 test --locked --offline --lib parser::accepts_token -- --exact\n",
            "cargo +1.98.1 test --locked --offline --lib parser::accepts_token -- --exact\r",
            "cargo +1.98.1 test --locked --offline --lib parser::accepts_token",
            "cargo +1.98.1 test --locked --offline --lib parser::accepts_token -- --exact --nocapture",
            "cargo +1.98.1 test --locked --offline --lib parser::accepts-token -- --exact",
            "cargo +1.98.1 test --locked --offline --tests parser::accepts_token -- --exact",
            "cargo +1.98.1 test --locked --offline --lib parser::accepts_token -- --exact; true",
        ] {
            assert!(
                defer(BoundaryAccess::Implementation, variant, &[], None).is_none(),
                "unexpectedly deferred {variant}"
            );
        }
    }

    #[test]
    fn valid_full_suite_diagnostic_allows_intentional_exact_test() {
        let command = "cargo test --locked --offline --lib parser::accepts_token -- --exact";
        let diagnostic = json!({
            "kind": "failure_diagnosis",
            "reference": "focused test reports a regression",
            "question": "Does the exact test name reproduce it?"
        });
        assert!(
            defer(
                BoundaryAccess::Implementation,
                command,
                &[],
                Some(&diagnostic)
            )
            .is_none()
        );
        let invalid = json!({"kind":"failure_diagnosis", "reference":"test"});
        assert!(defer(BoundaryAccess::Implementation, command, &[], Some(&invalid)).is_some());
    }
}
