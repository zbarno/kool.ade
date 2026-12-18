use crate::harness::prompt_catalog::{
    CoverageStatus, CoverageV1, ReviewOutcomeV1, ReviewVerdictV1,
};

pub(crate) fn catch_execution_panic<T>(
    execute: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(execute))
        .unwrap_or_else(|_| Err("independent reviewer execution panicked".into()))
}

/// Only controller-defined categories enter the persistent review record.
pub(super) fn provider_failure(error: crate::error::AppError) -> String {
    use crate::error::AppError;
    match error {
        AppError::HarnessExecutionFailed { failure } => {
            format!(
                "Independent reviewer invocation failed ({:?}).",
                failure.category
            )
        }
        AppError::HarnessTimedOut { .. } => "Independent reviewer invocation timed out.".into(),
        AppError::HarnessNotFound { .. } => "The independent reviewer tool is unavailable.".into(),
        AppError::ProviderCapabilityMismatch { .. } => {
            "The reviewer tool lacks a required capability.".into()
        }
        AppError::InvalidResponse { .. } => {
            "The reviewer tool returned an invalid response.".into()
        }
        _ => "The reviewer tool failed before a verdict could be checked.".into(),
    }
}

pub(super) fn validation_failure(error: String) -> String {
    match error.as_str() {
        "no JSON object found"
        | "model response exceeds 1 MiB"
        | "review subject hash does not match the immutable subject"
        | "output cites evidence absent from the application evidence manifest"
        | "plan review outcome is missing, inconsistent, or lacks evidence"
        | "review coverage is duplicate or omits a required acceptance check"
        | "review coverage includes a requirement outside the approved matrix"
        | "passed review coverage requires cited evidence" => {
            format!("Reviewer verdict rejected: {error}.")
        }
        // A decoder error can quote arbitrary provider output.
        _ => "The returned verdict did not satisfy the independent plan review schema.".into(),
    }
}

pub(super) fn unable_verdict(
    subject_hash: &str,
    requirements: &[String],
    evidence_ref: &str,
    reason: &str,
) -> ReviewVerdictV1 {
    ReviewVerdictV1 {
        subject_hash: subject_hash.to_owned(),
        examined_files: Vec::new(),
        tested_evidence_ids: Vec::new(),
        unexamined_areas: Vec::new(),
        pass: false,
        outcome: Some(ReviewOutcomeV1::ReviewUnable),
        coverage: requirements
            .iter()
            .map(|requirement| CoverageV1 {
                checklist_observation: None,
                requirement: requirement.clone(),
                status: CoverageStatus::Untested,
                evidence: vec![evidence_ref.to_owned()],
            })
            .collect(),
        findings: Vec::new(),
        untested: vec![reason.to_owned()],
    }
}

pub(super) fn sanitize_verdict(mut verdict: ReviewVerdictV1) -> ReviewVerdictV1 {
    for finding in &mut verdict.findings {
        finding.location = sanitize_text(&finding.location, 512);
        finding.repro = finding
            .repro
            .as_deref()
            .map(|value| sanitize_text(value, 2048));
        finding.proposed_correction = sanitize_text(&finding.proposed_correction, 4096);
    }
    verdict.untested = verdict
        .untested
        .iter()
        .map(|value| sanitize_text(value, 512))
        .collect();
    verdict
}

pub(crate) fn sanitize_text(value: &str, limit: usize) -> String {
    value
        .split_whitespace()
        .map(|word| {
            let normalized = word.replace('\\', "/").to_ascii_lowercase();
            if [
                "/home/",
                "/mnt/",
                "/users/",
                "/private/",
                "/tmp/",
                "c:/users/",
            ]
            .iter()
            .any(|prefix| normalized.contains(prefix))
            {
                "[local path]"
            } else {
                word
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(limit)
        .collect()
}
