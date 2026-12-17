use serde::{Deserialize, Serialize};
use std::path::Path;

mod verification;
pub(super) use verification::validate_verification_commands;

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Report {
    pub(crate) status: ReportStatus,
    pub(crate) blocker_disposition: BlockerDisposition,
    pub(crate) summary: String,
    pub(crate) acceptance_criteria: Vec<Criterion>,
    pub(crate) verification: Vec<String>,
    pub(crate) remaining: Vec<String>,
    #[serde(default)]
    pub(crate) human_choices: Vec<HumanChoice>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct HumanChoice {
    pub(crate) id: String,
    pub(crate) label: String,
    pub(crate) meaning: String,
    pub(crate) consequence: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ReportStatus {
    Complete,
    Blocked,
}

impl ReportStatus {
    pub(crate) fn wire_name(self) -> &'static str {
        match self {
            Self::Complete => "complete",
            Self::Blocked => "blocked",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum BlockerDisposition {
    None,
    MachineRepair,
    HumanAction,
    EnvironmentPrerequisite,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Criterion {
    pub(crate) criterion: String,
    pub(crate) evidence: String,
}

pub(crate) fn parse_report(text: &str) -> anyhow::Result<Report> {
    let mut value: serde_json::Value = serde_json::from_str(text)?;
    let object = value
        .as_object_mut()
        .ok_or_else(|| anyhow::anyhow!("Implementation report must be a JSON object"))?;
    let version = match object
        .remove("schemaVersion")
        .or_else(|| object.remove("schema_version"))
    {
        None => 0,
        Some(value) => value
            .as_u64()
            .ok_or_else(|| anyhow::anyhow!("Implementation report version must be an integer"))?,
    };
    anyhow::ensure!(
        version <= 2,
        "Unsupported implementation report version {version}"
    );
    if version == 0 {
        if object
            .get("blocker_disposition")
            .is_none_or(serde_json::Value::is_null)
        {
            let disposition = match object.get("status").and_then(serde_json::Value::as_str) {
                Some("complete") => "none",
                Some("blocked") => "human_action",
                _ => {
                    let report: Report = serde_json::from_value(value)?;
                    validate_human_choices(&report)?;
                    return Ok(report);
                }
            };
            object.insert(
                "blocker_disposition".into(),
                serde_json::Value::String(disposition.into()),
            );
        }
        if object
            .get("human_choices")
            .is_none_or(serde_json::Value::is_null)
        {
            object.insert("human_choices".into(), serde_json::Value::Array(Vec::new()));
        }
    }
    let report: Report = serde_json::from_value(value)?;
    validate_human_choices(&report)?;
    Ok(report)
}

pub(super) fn validate_report(report: &Report, ticket: &str) -> anyhow::Result<()> {
    validate_contract(report, ticket, true)
}

pub(super) fn validate_reconciliation_report(report: &Report, ticket: &str) -> anyhow::Result<()> {
    validate_contract(report, ticket, false)
}

fn validate_contract(report: &Report, ticket: &str, require_commands: bool) -> anyhow::Result<()> {
    validate_human_choices(report)?;
    anyhow::ensure!(
        report.status == ReportStatus::Complete
            && report.blocker_disposition == BlockerDisposition::None
            && report.remaining.is_empty(),
        "## Implementation blocked\n\n### What is complete\n\n{}\n\n### Next action(s)\n\n- {}",
        report.summary,
        if report.remaining.is_empty() {
            "Review the report and choose Resume implementation.".to_owned()
        } else {
            report.remaining.join("\n- ")
        }
    );
    anyhow::ensure!(
        !report.summary.trim().is_empty()
            && !report.acceptance_criteria.is_empty()
            && report
                .acceptance_criteria
                .iter()
                .all(|c| !c.criterion.trim().is_empty() && !c.evidence.trim().is_empty()),
        "Report lacks acceptance-criterion evidence"
    );
    let mut in_criteria = false;
    for line in ticket.lines() {
        if line.starts_with("## ") {
            in_criteria = line.trim().eq_ignore_ascii_case("## Acceptance criteria");
            continue;
        }
        if in_criteria && let Some(criterion) = line.trim().strip_prefix("- ") {
            anyhow::ensure!(
                report
                    .acceptance_criteria
                    .iter()
                    .any(|c| c.criterion.trim() == criterion.trim()),
                "Missing evidence for ticket acceptance criterion: {criterion}"
            );
        }
    }
    anyhow::ensure!(
        !require_commands || !report.verification.is_empty(),
        "Report lacks meaningful verification commands"
    );
    validate_verification_commands(&report.verification)?;
    Ok(())
}

fn validate_human_choices(report: &Report) -> anyhow::Result<()> {
    if report.human_choices.is_empty() {
        return Ok(());
    }
    anyhow::ensure!(
        report.status == ReportStatus::Blocked
            && report.blocker_disposition == BlockerDisposition::HumanAction,
        "Human choices are only valid for a human-action blocker"
    );
    anyhow::ensure!(
        report.human_choices.len() >= 2,
        "A single human action belongs in remaining steps, not as a choice"
    );
    let mut ids = std::collections::BTreeSet::new();
    for choice in &report.human_choices {
        anyhow::ensure!(
            !choice.id.trim().is_empty()
                && choice.id.trim().len() <= 48
                && choice
                    .id
                    .bytes()
                    .all(|byte| { byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-') })
                && ids.insert(choice.id.to_ascii_lowercase()),
            "Human choices need unique short IDs"
        );
        anyhow::ensure!(
            [&choice.label, &choice.meaning, &choice.consequence]
                .iter()
                .all(|part| !part.trim().is_empty() && part.chars().count() <= 600),
            "Human choices need a label, meaning, and consequence"
        );
    }
    Ok(())
}

pub(crate) fn response_contract() -> &'static str {
    "\n\nREPORT FORMAT: Include schemaVersion: 2 and blocker_disposition: `none` for complete, `machine_repair` for a code, test, or tool failure this task repository can repair, `human_action` for a decision that needs an operator, or `environment_prerequisite` when required host tools, dependencies, caches, or network access are unavailable to this sandbox. Pending application-owned mandatory final verification, fresh independent review, QA, or publication alone is not an environment prerequisite, machine repair, or human action. After all in-scope edits, corrections, and focused verification are finished, report complete with blocker_disposition `none` and `remaining: []`; list the actual focused commands in verification and their observed outcomes in summary. Do not claim application-owned checks passed unless results were provided. Environment prerequisites are not machine repairs: state the concrete missing resource and the smallest action needed to provide it, then stop. Preserve genuine hard stops with their evidence. Classify the actual cause, not the role name. Keep working through every feasible acceptance criterion in this assignment; missing work or completing only one slice is not a blocker. Use `machine_repair` only for a concrete failure that prevents further feasible work, and preserve genuine blockers and stop conditions. Include the exact issue and consequence in summary. `verification` and `remaining` must each be JSON arrays of plain strings; do not use objects, maps, or command/result records in either array. Verification entries must be exact runnable commands only: no pass/fail annotations, output, or broker tools such as `koolade_dependency`; put outcomes in summary. Do not strip, split, or silently omit an invalid entry, and do not sanitize it: correct the report. A complete implementation report must include at least one runnable, read-only, focused check relevant to the change. Do not report formatting commands that write files, or `git diff --check`; Kool.ad/e checks the candidate diff directly. Keep command entries exact and put outcomes in the narrative summary. For Rust, verification entries may use `cargo check --locked --offline --tests` or, when appropriate, `cargo test --locked --offline --lib` followed by a real filter for an existing test. For example, `\"verification\": [\"cargo test --locked --offline --lib parser::tests::accepts_input\"]`; this example is illustrative only: replace it with an actual test and filter from this repository and confirm at least one test executed. Never include placeholder text in a verification command. `koolade_dependency` is only the application broker for locked-package restoration (such as `cargo fetch --locked --offline`), not verification; restoration or dependency preparation does not grant offline verification approval. Obtain that approval separately before running offline checks. If a locked package remains unavailable, report an environment prerequisite and do not edit source, tests, or package files to work around this environment-only blocker. Make edits in a separate tool call from checks. Make related edits together before focused checks; do not repeat an adequate focused compile check when inputs have not changed. During an interrupted run, preserve concise evidence for failed test assumptions in the partial handoff. During intermediate corrections, do not repeat successful mandatory full-suite checks when inputs are unchanged; preserve all mandatory gates for Kool.ad/e's final completion verification. Reconciliation reports may use an empty verification array because Kool.ad/e runs mandatory gates. Return `human_choices` as an array of issue-specific `{id,label,meaning,consequence}` objects only when a person must choose between real alternatives; use an empty array for a single required action. Give each choice a unique short ID, explain what it means and what happens if chosen, and do not invent alternatives or impose a fixed option count. Put required human steps in `remaining`, separate from Kool.ad/e's follow-up.\n"
}

pub(crate) fn required_response_shape() -> &'static str {
    "Return a complete JSON object with exactly these top-level keys: schemaVersion, status, blocker_disposition, summary, acceptance_criteria, verification, remaining, human_choices. The status value must be exactly `complete` or `blocked`; no other status is valid. Each acceptance_criteria item must be an object with exactly these keys: criterion and evidence. Copy criterion text verbatim from the ticket and provide concrete, traceable evidence for its outcome."
}

pub(crate) fn feasibility_preflight() -> &'static str {
    "FEASIBILITY PREFLIGHT — before edits or expensive checks, compare every requirement about an exact file list, commit footprint, history, or frozen baseline against the actual base commit and reachable history. If a requirement is already impossible because published commits contain forbidden changes, or would require rewriting history or out-of-scope files, stop and report blocked before implementation. Name the exact conflicting requirement and show the smallest concrete evidence. Derive any decision options only from this task's evidence; do not reuse remedies or assumptions from unrelated tasks. If evidence supports only one human action, report a step instead of inventing choices. Do not spend recovery turns repeating checks that cannot change this fact. Distinguish this from a code or test defect that can be repaired in this task repository.\n\n"
}

pub(super) fn external_blocker(report: &Report) -> bool {
    report.status == ReportStatus::Blocked
        && matches!(
            report.blocker_disposition,
            BlockerDisposition::HumanAction | BlockerDisposition::EnvironmentPrerequisite
        )
}

pub(super) fn external_blocker_detail(report: &Report, report_path: &Path) -> String {
    let choices = report
        .human_choices
        .iter()
        .map(|choice| {
            format!(
                "- ({}) {}\n  Means: {}\n  If chosen: {}",
                choice.id, choice.label, choice.meaning, choice.consequence
            )
        })
        .collect::<Vec<_>>();
    let choices = if choices.is_empty() {
        String::new()
    } else {
        format!("\n\n### Options\n\n{}", choices.join("\n"))
    };
    if report.blocker_disposition == BlockerDisposition::EnvironmentPrerequisite {
        format!(
            "## Waiting for environment\n\n{}{}\n\n### Next action(s)\n\n- {}\n\nFull report: {}\n\nProvision the required tools or dependencies, then resume implementation.",
            report.summary,
            choices,
            report.remaining.join("\n- "),
            report_path.display()
        )
    } else {
        format!(
            "## Waiting for user action\n\n{}{}\n\n### Next action(s)\n\n- {}\n\nFull report: {}\n\nResume implementation after these actions are complete.",
            report.summary,
            choices,
            report.remaining.join("\n- "),
            report_path.display()
        )
    }
}

#[cfg(test)]
#[path = "report/tests.rs"]
mod tests;
