pub(in crate::core::implementation::code_review) struct ChecklistValidationContext<'a> {
    pub(in crate::core::implementation::code_review) checklist_requirement_ids:
        Option<&'a [String]>,
    pub(in crate::core::implementation::code_review) has_application_verification: bool,
    pub(in crate::core::implementation::code_review) paths: &'a [String],
    pub(in crate::core::implementation::code_review) diff_text: &'a str,
    pub(in crate::core::implementation::code_review) report_summary: &'a str,
    pub(in crate::core::implementation::code_review) application_commands: &'a [String],
    pub(in crate::core::implementation::code_review) checklist_bindings:
        &'a [super::super::review::checklist_binding::NewTestBinding],
}

pub(in crate::core::implementation::code_review) fn validate_checklist_coverage(
    verdict: &crate::harness::prompt_catalog::ReviewVerdictV1,
    evidence_ids: &std::collections::HashSet<String>,
    context: ChecklistValidationContext<'_>,
) -> anyhow::Result<()> {
    let ChecklistValidationContext {
        checklist_requirement_ids,
        has_application_verification,
        paths,
        diff_text,
        report_summary,
        application_commands,
        checklist_bindings,
    } = context;
    let Some(checklist_ids) = checklist_requirement_ids else {
        return Ok(());
    };
    let checklist_id = "validated-repair-checklist-v1";
    anyhow::ensure!(
        !checklist_ids.is_empty() && evidence_ids.contains(checklist_id),
        "Independent code review cannot assess a checklist without validated checklist evidence"
    );
    let mut observations = std::collections::HashSet::new();
    for id in checklist_ids {
        let rows = verdict
            .coverage
            .iter()
            .filter(|coverage| coverage.requirement == *id)
            .collect::<Vec<_>>();
        anyhow::ensure!(
            rows.len() == 1,
            "Independent code review must assess each validated checklist item exactly once"
        );
        let row = rows[0];
        let citations = &row.evidence;
        if matches!(
            row.status,
            crate::harness::prompt_catalog::CoverageStatus::Pass
        ) {
            anyhow::ensure!(
                has_application_verification,
                "Independent code review cannot pass checklist items without application test evidence"
            );
            row.checklist_observation.as_ref().ok_or_else(|| {
                anyhow::anyhow!(
                    "Each passing checklist item requires a concrete checklist observation"
                )
            })?;
        }
        if let Some(observation) = &row.checklist_observation {
            anyhow::ensure!(
                paths.contains(&observation.file)
                    && !observation.observation.trim().is_empty()
                    && observation.observation.trim().len() >= 16
                    && observation.observation.len() <= 1024
                    && observation.observation.contains(id.as_str())
                    && !observation.command.trim().is_empty()
                    && observation.command.len() <= 1024
                    && observations.insert(observation.observation.trim().to_lowercase()),
                "Checklist observations must be bounded, unique, and tied to an examined frozen path"
            );
        }
        anyhow::ensure!(
            citations.iter().any(|evidence| evidence == checklist_id)
                && citations
                    .iter()
                    .all(|evidence| evidence_ids.contains(evidence)),
            "Each checklist item row must cite its validated checklist and offered evidence"
        );
        if matches!(
            row.status,
            crate::harness::prompt_catalog::CoverageStatus::Pass
        ) {
            let observation = row.checklist_observation.as_ref().ok_or_else(|| {
                anyhow::anyhow!(
                    "Each passing checklist item requires a concrete checklist observation"
                )
            })?;
            let command = &observation.command;
            anyhow::ensure!(
                application_commands
                    .iter()
                    .any(|allowed| allowed == command)
                    && text_is_in_cited_chunks(
                        report_summary,
                        citations,
                        "verified-test-report-",
                        command
                    ),
                "Checklist observation command must be application-validated and present in its cited report chunks"
            );
            let file_chunks = diff_chunks_for_path(diff_text, &observation.file, citations, paths)?;
            anyhow::ensure!(
                !file_chunks.is_empty(),
                "Checklist observation file must belong to a cited frozen diff chunk"
            );
            if !checklist_bindings.is_empty() {
                let binding = checklist_bindings
                    .iter()
                    .find(|binding| binding.requirement == *id)
                    .ok_or_else(|| {
                        anyhow::anyhow!(
                            "new-test checklist pass has no application-bound test command mapping"
                        )
                    })?;
                anyhow::ensure!(
                    observation.file == binding.changed_path
                        && command == &binding.command
                        && observation.observation.contains(&binding.new_test)
                        && citations
                            .iter()
                            .any(|evidence| evidence == "checklist-test-bindings-v1")
                        && evidence_ids.contains("checklist-test-bindings-v1")
                        && text_is_in_cited_chunks(
                            report_summary,
                            citations,
                            "verified-test-report-",
                            &binding.new_test
                        )
                        && text_is_in_cited_chunks(
                            report_summary,
                            citations,
                            "verified-test-report-",
                            &binding.changed_path
                        ),
                    "New-test checklist pass must cite its exact application-bound command, changed path, and distinct test name"
                );
            }
            anyhow::ensure!(
                citations
                    .iter()
                    .any(|evidence| evidence.starts_with("diff-"))
                    && citations.iter().any(|evidence| {
                        evidence.starts_with("verified-test-report-")
                            && verdict.tested_evidence_ids.contains(evidence)
                    })
                    && citations
                        .iter()
                        .any(|evidence| evidence == "application-verification-results-v1"),
                "Each checklist item pass must cite its frozen diff chunk and a tested application-validated report"
            );
        }
    }
    Ok(())
}

fn text_is_in_cited_chunks(text: &str, citations: &[String], prefix: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    let cited = citations
        .iter()
        .filter_map(|citation| {
            citation
                .strip_prefix(prefix)
                .and_then(|number| number.parse::<usize>().ok())
        })
        .collect::<std::collections::HashSet<_>>();
    let chunks = chunks(text);
    for (start, _) in text.match_indices(needle) {
        let end = start + needle.len();
        let mut offset = 0usize;
        let mut covered = true;
        for (index, chunk) in chunks.iter().enumerate() {
            let chunk_end = offset + chunk.len();
            if start < chunk_end && end > offset && !cited.contains(&index) {
                covered = false;
            }
            offset = chunk_end;
        }
        if covered {
            return true;
        }
    }
    false
}

fn chunks(text: &str) -> Vec<&str> {
    chunk_ranges(text)
        .into_iter()
        .map(|(start, end)| &text[start..end])
        .collect()
}

fn chunk_ranges(text: &str) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    let mut start = 0;
    while start < text.len() {
        let mut end = (start + 8 * 1024).min(text.len());
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        ranges.push((start, end));
        start = end;
    }
    ranges
}

fn diff_chunks_for_path<'a>(
    diff: &'a str,
    path: &str,
    citations: &[String],
    paths: &[String],
) -> anyhow::Result<Vec<&'a str>> {
    anyhow::ensure!(
        paths.iter().any(|candidate| candidate == path),
        "Checklist observation path is outside the frozen diff"
    );
    let lines = diff.split_inclusive('\n').collect::<Vec<_>>();
    let mut sections = Vec::new();
    let mut section_start = 0usize;
    let mut active_path: Option<String> = None;
    let mut absolute = 0usize;
    for line in &lines {
        if line.starts_with("diff --git ") {
            if let Some(previous) = active_path.take() {
                sections.push((previous, section_start, absolute));
            }
            section_start = absolute;
        } else if let Some(value) = line.strip_prefix("+++ b/") {
            let candidate = value.trim_end_matches(['\r', '\n']);
            if paths.iter().any(|known| known == candidate) {
                active_path = Some(candidate.to_owned());
            }
        }
        absolute += line.len();
    }
    if let Some(previous) = active_path {
        sections.push((previous, section_start, diff.len()));
    }
    let target_ranges = sections
        .into_iter()
        .filter(|(candidate, _, _)| candidate == path)
        .map(|(_, start, end)| (start, end))
        .collect::<Vec<_>>();
    let all_ranges = chunk_ranges(diff);
    let selected = citations
        .iter()
        .filter_map(|citation| citation.strip_prefix("diff-")?.parse::<usize>().ok())
        .filter_map(|index| all_ranges.get(index).copied());
    let mut result = Vec::new();
    for (start, end) in selected {
        if target_ranges.iter().any(|(a, b)| start < *b && end > *a) {
            result.push(&diff[start..end]);
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_values_spanning_an_offered_chunk_boundary_require_both_chunks() {
        let value = format!("{}cargo test --test focused", "x".repeat(8 * 1024 - 5));
        assert!(text_is_in_cited_chunks(
            &value,
            &[
                "verified-test-report-0".into(),
                "verified-test-report-1".into()
            ],
            "verified-test-report-",
            "cargo test --test focused"
        ));
        assert!(!text_is_in_cited_chunks(
            &value,
            &["verified-test-report-0".into()],
            "verified-test-report-",
            "cargo test --test focused"
        ));
    }

    #[test]
    fn continuing_hunks_remain_bound_to_the_same_path_across_diff_chunks() {
        let diff = format!(
            "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n{}\n@@ -900 +900 @@\nlast hunk\n",
            "x".repeat(8 * 1024)
        );
        let cited = vec!["diff-1".to_owned()];
        let paths = vec!["src/lib.rs".to_owned()];
        assert!(
            diff_chunks_for_path(&diff, "src/lib.rs", &cited, &paths)
                .unwrap()
                .iter()
                .any(|chunk| chunk.contains("last hunk"))
        );
    }
}
