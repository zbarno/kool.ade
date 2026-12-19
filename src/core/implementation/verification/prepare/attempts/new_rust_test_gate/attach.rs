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
                let tokens = criterion
                    .evidence
                    .split_ascii_whitespace()
                    .collect::<Vec<_>>();
                if tokens.first().copied() != Some(binding.marker.as_str()) {
                    return false;
                }
                let Some(fields) =
                    crate::core::implementation::repair_checklist::report_citation_fields(&tokens)
                else {
                    return false;
                };
                let paths = fields
                    .iter()
                    .filter(|(_, key, _)| *key == "changed-path")
                    .collect::<Vec<_>>();
                let tests = fields
                    .iter()
                    .filter(|(_, key, _)| *key == "new-test")
                    .collect::<Vec<_>>();
                paths.len() == 1
                    && paths[0].2 == binding.changed_path
                    && tests.len() == 1
                    && crate::core::implementation::repair_checklist::reported_test_name(tests[0].2)
                        == Some(binding.reported_test.as_str())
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
