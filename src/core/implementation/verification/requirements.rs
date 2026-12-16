use super::*;
use std::collections::BTreeSet;

const CANONICAL_CARGO_FORMAT_GATE: &str = "cargo +1.98.1 fmt --all --check";

pub(super) fn already_verified(
    dir: &Path,
    state: &Implementation,
    clean: bool,
    head: &str,
) -> anyhow::Result<bool> {
    let pending =
        crate::core::implementation::initial_reconciliation::pending_required_verification(dir)?;
    Ok(clean
        && !state
            .manager_repair_context
            .as_ref()
            .is_some_and(|repair| !repair.is_runtime_qa() && repair.reviewed_head_sha == head)
        && state.verified_head.as_deref() == Some(head)
        && crate::core::implementation::initial_reconciliation::verified_report_covers(
            dir, &pending,
        )
        && (!state.auto_merge || dir.join("verified-report.json").exists()))
}

#[cfg(test)]
#[path = "requirements_tests.rs"]
mod repair_tests;

mod app_owned;

pub(super) fn confirmed_app_owned_commands(
    dir: &Path,
    task_gates: &[String],
    integration_gates: &[String],
) -> anyhow::Result<Vec<String>> {
    app_owned::confirmed_commands(dir, task_gates, integration_gates)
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
    let required = app_owned::confirmed_commands(dir, task_gates, integration_gates)?;
    for reported_command in reported {
        let is_required = required.contains(reported_command)
            || crate::core::implementation::initial_reconciliation::required_command_for_report(
                &required,
                reported_command,
            )
            .is_some();
        anyhow::ensure!(
            is_required || !is_scratch_git_diff_check(reported_command),
            "Do not run `git diff --check` as a reported scratch verification command; Kool.ad/e checks the candidate repository directly after verification. Remove it from the report and provide a runnable focused check instead."
        );
    }
    let mut reported_commands = Vec::new();
    for command in reported {
        append_reported_check(&required, &mut reported_commands, command);
    }
    reported_commands.retain(|command| !required.contains(command));
    let format_gate_first = required
        .first()
        .is_some_and(|gate| gate == CANONICAL_CARGO_FORMAT_GATE);
    let mut commands = Vec::new();
    if format_gate_first {
        commands.push(CANONICAL_CARGO_FORMAT_GATE.to_owned());
    }
    commands.extend(reported_commands);
    for command in &required {
        if !commands.contains(command) {
            commands.push(command.clone());
        }
    }
    Ok(VerificationCommands {
        commands,
        application_owned: required.into_iter().collect(),
    })
}

fn is_scratch_git_diff_check(command: &str) -> bool {
    let mut segment = String::new();
    let mut quote = None;
    let mut escaped = false;
    let mut found = false;
    for character in command.chars() {
        if escaped {
            segment.push(character);
            escaped = false;
            continue;
        }
        if character == '\\' && quote != Some('\'') {
            escaped = true;
            continue;
        }
        if let Some(delimiter) = quote {
            if character == delimiter {
                quote = None;
            } else {
                segment.push(character);
            }
            continue;
        }
        if matches!(character, '\'' | '"' | '`') {
            quote = Some(character);
        } else if matches!(character, ';' | '|' | '&' | '\n' | '\r') {
            found |= is_exact_diff_check(&segment);
            segment.clear();
        } else {
            segment.push(character);
        }
    }
    found || is_exact_diff_check(&segment)
}

fn is_exact_diff_check(segment: &str) -> bool {
    segment.split_whitespace().eq(["git", "diff", "--check"])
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
    fn equivalent_reported_gate_is_deduplicated_when_moved_ahead_of_required_gates() {
        let directory = tempfile::tempdir().unwrap();
        let required = "cd -- 'Source' && dotnet test";
        let plan = commands_to_run(
            directory.path(),
            &["dotnet test".into(), required.into()],
            &[required.into()],
            &[],
        )
        .unwrap();
        assert_eq!(plan.commands, vec![required.to_owned()]);
        assert!(plan.application_owned.contains(required));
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

    #[test]
    fn required_format_gate_precedes_scratch_cargo_checks_and_required_order_is_preserved() {
        let directory = tempfile::tempdir().unwrap();
        let mandatory = [
            CANONICAL_CARGO_FORMAT_GATE,
            "cargo +1.98.1 nextest run --locked --all-targets --no-fail-fast",
            "cargo +1.98.1 test --locked --doc",
            "cargo +1.98.1 clippy --locked --all-targets -- -D warnings",
        ];
        let plan = commands_to_run(
            directory.path(),
            &[
                mandatory[0].into(),
                mandatory[1].into(),
                "cargo +1.98.1 test --locked --offline --lib focused".into(),
            ],
            &mandatory
                .iter()
                .map(|gate| (*gate).to_owned())
                .collect::<Vec<_>>(),
            &[],
        )
        .unwrap();
        assert_eq!(plan.commands[0], CANONICAL_CARGO_FORMAT_GATE);
        assert_eq!(
            plan.commands,
            [
                CANONICAL_CARGO_FORMAT_GATE,
                "cargo +1.98.1 test --locked --offline --lib focused",
                mandatory[1],
                mandatory[2],
                mandatory[3],
            ]
        );
        for gate in mandatory {
            assert!(plan.application_owned.contains(gate));
            assert_eq!(
                plan.commands
                    .iter()
                    .filter(|command| command.as_str() == gate)
                    .count(),
                1
            );
        }
    }

    #[test]
    fn non_cargo_scratch_checks_keep_their_existing_order() {
        let directory = tempfile::tempdir().unwrap();
        let required = ["dotnet test", "npm test"];
        let plan = commands_to_run(
            directory.path(),
            &["npm run focused".into()],
            &required.map(str::to_owned),
            &[],
        )
        .unwrap();
        assert_eq!(
            plan.commands,
            ["npm run focused", "dotnet test", "npm test"]
        );
    }

    #[test]
    fn format_gate_is_not_moved_ahead_when_it_is_not_first_required() {
        let directory = tempfile::tempdir().unwrap();
        let required = ["cargo test --locked", CANONICAL_CARGO_FORMAT_GATE];
        let plan = commands_to_run(
            directory.path(),
            &["cargo check --locked --offline".into()],
            &required.map(str::to_owned),
            &[],
        )
        .unwrap();
        assert_eq!(
            plan.commands,
            ["cargo check --locked --offline", required[0], required[1]]
        );
    }

    #[test]
    fn scratch_report_rejects_exact_git_diff_check_with_correction_guidance() {
        let directory = tempfile::tempdir().unwrap();
        let error = match commands_to_run(directory.path(), &["git diff --check".into()], &[], &[])
        {
            Ok(_) => panic!("accepted scratch git diff check"),
            Err(error) => error.to_string(),
        };
        assert!(error.contains("candidate repository directly"));
        assert!(error.contains("focused check"));
    }

    #[test]
    fn required_git_diff_check_is_preserved_and_suffix_text_is_not_rejected() {
        let directory = tempfile::tempdir().unwrap();
        let required = "git diff --check";
        let plan = commands_to_run(
            directory.path(),
            &[required.into()],
            &[required.into()],
            &[],
        )
        .unwrap();
        assert_eq!(plan.commands, vec![required.to_owned()]);
        let plan = commands_to_run(
            directory.path(),
            &["echo git diff --check".into()],
            &[],
            &[],
        )
        .unwrap();
        assert_eq!(plan.commands, ["echo git diff --check"]);
        assert!(!is_scratch_git_diff_check("echo 'git diff --check'"));
        assert!(!is_scratch_git_diff_check("git diff --check --cached"));
        assert!(!is_scratch_git_diff_check("git diff --checker"));
        assert!(!is_scratch_git_diff_check("printf 'x;git diff --check;y'"));
        assert!(is_scratch_git_diff_check("printf x\ngit diff --check"));
        assert!(is_scratch_git_diff_check("echo ok && git diff --check"));
    }
}
