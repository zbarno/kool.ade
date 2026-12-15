use super::*;
use std::collections::BTreeSet;

pub(super) fn already_verified(
    dir: &Path,
    state: &Implementation,
    clean: bool,
    head: &str,
) -> anyhow::Result<bool> {
    let pending =
        crate::core::implementation::initial_reconciliation::pending_required_verification(dir)?;
    Ok(clean
        && state.verified_head.as_deref() == Some(head)
        && crate::core::implementation::initial_reconciliation::verified_report_covers(
            dir, &pending,
        )
        && (!state.auto_merge || dir.join("verified-report.json").exists()))
}

pub(super) struct VerificationCommands {
    pub(super) commands: Vec<String>,
    pub(super) application_owned: BTreeSet<String>,
}

pub(super) fn commands_to_run(
    dir: &Path,
    reported: &[String],
    task_gates: &[String],
    integration_gates: &[String],
) -> anyhow::Result<VerificationCommands> {
    crate::core::implementation::report::validate_verification_commands(reported)?;
    let plan_gates =
        crate::core::implementation::initial_reconciliation::required_verification(dir)?;
    let mut required = plan_gates.clone();
    for gate in task_gates.iter().chain(integration_gates) {
        if !required.contains(gate) {
            required.push(gate.clone());
        }
    }
    let mut commands = required.clone();
    for command in reported {
        append_reported_check(&required, &mut commands, command);
    }
    Ok(VerificationCommands {
        commands,
        application_owned: required.into_iter().collect(),
    })
}

fn append_reported_check(required: &[String], commands: &mut Vec<String>, reported: &str) {
    if let Some(required) =
        crate::core::implementation::initial_reconciliation::required_command_for_report(
            required, reported,
        )
    {
        if !commands.iter().any(|command| command == required) {
            commands.push(required.to_owned());
        }
    } else if !commands.iter().any(|command| command == reported) {
        commands.push(reported.to_owned());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bare_report_uses_unique_scoped_required_check_even_when_not_pending() {
        let required = vec!["cd -- 'Source' && dotnet test".into()];
        let mut commands = Vec::new();

        append_reported_check(&required, &mut commands, "dotnet test");

        assert_eq!(commands, ["cd -- 'Source' && dotnet test"]);
    }

    #[test]
    fn explicit_report_scope_different_from_requirement_is_preserved() {
        let required = vec!["cd -- 'Source' && dotnet test".into()];
        let mut commands = Vec::new();

        append_reported_check(&required, &mut commands, "cd -- 'ClientApp' && dotnet test");

        assert_eq!(commands, ["cd -- 'ClientApp' && dotnet test"]);
    }

    #[test]
    fn command_planning_rejects_persisted_broker_entries_without_exposing_them() {
        let directory = tempfile::tempdir().unwrap();
        for entry in [
            "koolade_dependency",
            "koolade_dependency\tcargo fetch --locked",
        ] {
            let persisted = serde_json::json!({"verification": [entry]}).to_string();
            let report: serde_json::Value = serde_json::from_str(&persisted).unwrap();
            let reported = report["verification"]
                .as_array()
                .unwrap()
                .iter()
                .map(|command| command.as_str().unwrap().to_owned())
                .collect::<Vec<_>>();
            let error = match commands_to_run(directory.path(), &reported, &[], &[]) {
                Ok(_) => panic!("accepted broker command"),
                Err(error) => error.to_string(),
            };
            assert!(error.contains("Invalid verification entry 1"));
            assert!(!error.contains("koolade_dependency"));
            assert!(!error.contains("cargo fetch"));
        }
    }
}
