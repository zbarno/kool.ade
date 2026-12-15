use super::*;
use std::path::PathBuf;

pub(super) struct PreparedReport {
    pub(super) outcome: crate::harness::HarnessOutcome,
    pub(super) report_path: PathBuf,
    pub(super) parsed: anyhow::Result<Report>,
    pub(super) machine_repair_assignment: bool,
    pub(super) machine_repair_context: String,
    pub(super) blocked_report: bool,
}

pub(super) fn prepare(
    runner: &Runner,
    dir: &Path,
    report_path: PathBuf,
    outcome: crate::harness::HarnessOutcome,
    manifest: Option<&crate::harness::prompt_catalog::PromptManifest>,
    stamp: i64,
) -> anyhow::Result<PreparedReport> {
    let mut machine_repair_assignment = false;
    let mut machine_repair_context = String::new();
    runner.remaining()?;
    runner.remaining()?;
    let final_is_report = crate::harness::pi_extract::extract_json_object(&outcome.final_text)
        .is_some_and(|json| super::catalog::parse_catalog_report(&json, manifest).is_ok());
    let report_text = if final_is_report {
        outcome.final_text.clone()
    } else {
        fs::read_to_string(&report_path)
            .ok()
            .filter(|text| !text.trim().is_empty())
            .unwrap_or_else(|| outcome.final_text.clone())
    };
    if final_is_report && !report_path.exists() {
        crate::artifacts::atomic_write(&report_path, &report_text)?;
    }
    if outcome.final_text != report_text || !final_is_report {
        crate::artifacts::atomic_write(
            &dir.join(format!("{stamp}-response.txt")),
            &outcome.final_text,
        )?;
    }
    let parsed = crate::harness::pi_extract::extract_json_object(&report_text)
                .ok_or_else(|| anyhow::anyhow!("No complete JSON implementation report. Return JSON with status, blocker_disposition, summary, acceptance_criteria, verification, and remaining."))
                .and_then(|json| {
                    super::catalog::parse_catalog_report(
                        &json,
                        manifest,
                    )
                });
    if let Ok(report) = &parsed {
        machine_repair_assignment = request::machine_repair_report(report);
        machine_repair_context = if machine_repair_assignment {
            let correction = format!(
                "Summary: {}\nRemaining:\n{}",
                report.summary,
                report.remaining.join("\n")
            );
            crate::core::context_build::clip(&crate::error::redact_secrets(&correction), 2_500)
        } else {
            String::new()
        };
    }
    // A blocked report is a recovery checkpoint, not an immediate
    // terminal state. Feed its evidence and remaining work through the
    // same bounded correction loop used for report and verification
    // failures. The shared deadline and healing limit still prevent an
    // unrecoverable external dependency from looping forever.
    let blocked_report = parsed
        .as_ref()
        .is_ok_and(|report| report.status == ReportStatus::Blocked);
    Ok(PreparedReport {
        outcome,
        report_path,
        parsed,
        machine_repair_assignment,
        machine_repair_context,
        blocked_report,
    })
}
