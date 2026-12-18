//! Validate a CodeReviewer response against the full reviewed change and application evidence.

#[path = "verdict/checklist.rs"]
mod checklist;
pub(super) use checklist::{ChecklistValidationContext, validate_checklist_coverage};

pub(super) fn check(
    response: &str,
    subject_hash: &str,
    evidence_ids: &std::collections::HashSet<String>,
    requirements: &[String],
    paths: &[String],
    checklist_context: ChecklistValidationContext<'_>,
) -> anyhow::Result<crate::harness::prompt_catalog::ReviewVerdictV1> {
    let context = crate::harness::prompt_catalog::OutputValidationContext {
        expected_subject_hash: Some(subject_hash),
        evidence_ids: evidence_ids.clone(),
        required_requirements: requirements.to_vec(),
        ..Default::default()
    };
    let verdict = match crate::harness::prompt_catalog::validate_output_with_context(
        crate::harness::prompt_catalog::PromptRole::CodeReviewer,
        response,
        &context,
    )
    .map_err(anyhow::Error::msg)?
    {
        crate::harness::prompt_catalog::RoleOutputV1::Review(verdict) => verdict,
        _ => anyhow::bail!("CodeReviewer returned an unexpected output schema"),
    };
    let mut examined_files = verdict.examined_files.clone();
    let mut affected_paths = paths.to_vec();
    examined_files.sort();
    affected_paths.sort();
    anyhow::ensure!(
        examined_files == affected_paths,
        "Independent code review must enumerate every affected file in the frozen diff"
    );
    anyhow::ensure!(
        verdict.findings.iter().all(|finding| {
            finding
                .location_detail
                .as_ref()
                .is_some_and(|location| paths.contains(&location.file))
        }),
        "Independent code review finding location is outside the frozen diff"
    );
    anyhow::ensure!(
        !verdict.pass
            || verdict.coverage.iter().all(|coverage| coverage
                .evidence
                .iter()
                .any(|id| id.starts_with("verified-test-report-"))),
        "Independent code review did not cite the application-validated test receipt for each acceptance check"
    );
    checklist::validate_checklist_coverage(&verdict, evidence_ids, checklist_context)?;
    Ok(verdict)
}

#[cfg(test)]
#[path = "verdict/tests.rs"]
mod tests;
