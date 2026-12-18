use super::*;

pub(in crate::core::implementation::verification::prepare) fn attach_verified_commands(
    report: &mut Report,
    bindings: Option<&[VerifiedTestCommand]>,
) -> anyhow::Result<()> {
    let Some(bindings) = bindings else {
        return Ok(());
    };
    for binding in bindings {
        let rows = report
            .acceptance_criteria
            .iter_mut()
            .filter(|criterion| {
                criterion.evidence.split_ascii_whitespace().next() == Some(&binding.marker)
                    && criterion
                        .evidence
                        .contains(&format!("changed-path={}", binding.changed_path))
                    && criterion
                        .evidence
                        .contains(&format!("new-test={}", binding.reported_test))
            })
            .collect::<Vec<_>>();
        anyhow::ensure!(
            rows.len() == 1,
            "verified new-test command could not be attached to its unique checklist report row"
        );
        let evidence = &mut rows.into_iter().next().expect("one report row").evidence;
        anyhow::ensure!(
            !evidence.contains("new-test-command-sha256="),
            "provider supplied an application-reserved new-test command binding"
        );
        evidence.push_str(&format!(
            " new-test-command-sha256={}",
            binding.command_sha256
        ));
    }
    Ok(())
}
