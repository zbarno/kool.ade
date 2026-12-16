use super::super::BoundaryAccess;
use crate::harness::AppOwnedFullSuiteGate;
use serde_json::Value;

pub(super) fn defer(
    access: BoundaryAccess,
    command: &str,
    confirmed_app_owned_gates: &[AppOwnedFullSuiteGate],
    diagnostic: Option<&Value>,
) -> Option<String> {
    let gate = AppOwnedFullSuiteGate::from_command(command.trim())?;
    if access != BoundaryAccess::Implementation
        || !confirmed_app_owned_gates.contains(&gate)
        || valid_diagnostic(diagnostic)
    {
        return None;
    }
    Some("Deferred by Kool.ad/e: this canonical full Rust suite command was not executed during the implementation worker session because the application runs it during final verification. This is not a test result and does not establish success or failure. Run a focused test for the changed behavior instead. To run the full suite for a specific failure diagnosis or exact task requirement, retry with `full_suite_diagnostic` containing `kind` (`failure_diagnosis` or `task_requirement`), `reference`, and `question`.".into())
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
}
