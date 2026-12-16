use std::path::Path;

pub(super) fn confirmed_commands(
    dir: &Path,
    task_gates: &[String],
    integration_gates: &[String],
) -> anyhow::Result<Vec<String>> {
    let mut required =
        crate::core::implementation::initial_reconciliation::required_verification(dir)?;
    for gate in task_gates.iter().chain(integration_gates) {
        if !required.contains(gate) {
            required.push(gate.clone());
        }
    }
    Ok(required)
}

#[cfg(test)]
mod tests {
    use super::confirmed_commands;

    #[test]
    fn no_pinned_plan_or_task_requirements_confirms_no_gates() {
        let directory = tempfile::tempdir().unwrap();
        assert!(
            confirmed_commands(directory.path(), &[], &[])
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn application_task_requirements_are_returned_as_confirmed_gates() {
        let directory = tempfile::tempdir().unwrap();
        let task_gate = "cargo +1.98.1 nextest run --locked --all-targets --no-fail-fast";
        assert_eq!(
            confirmed_commands(directory.path(), &[task_gate.into()], &[]).unwrap(),
            [task_gate]
        );
    }
}
