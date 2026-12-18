use super::*;
use serde::Serialize;

const MAX_REVIEW_COMMANDS: usize = 128;

#[derive(Serialize)]
pub(in crate::core::implementation::code_review) struct AppVerification {
    pub(in crate::core::implementation::code_review) task_uid: String,
    pub(in crate::core::implementation::code_review) verified_head: String,
    pub(in crate::core::implementation::code_review) report_sha256: String,
    pub(in crate::core::implementation::code_review) successful_commands: Vec<String>,
    pub(in crate::core::implementation::code_review) successful_commands_sha256: String,
}

pub(in crate::core::implementation::code_review) fn from_bound_report(
    task_uid: &str,
    head: &str,
    report: &str,
) -> anyhow::Result<Option<AppVerification>> {
    let Ok(parsed) = serde_json::from_str::<crate::core::implementation::report::Report>(report)
    else {
        return Ok(None);
    };
    if parsed.status != crate::core::implementation::report::ReportStatus::Complete
        || parsed.blocker_disposition
            != crate::core::implementation::report::BlockerDisposition::None
        || !parsed.remaining.is_empty()
    {
        return Ok(None);
    }
    let commands = parsed.verification;
    if commands.is_empty()
        || commands.len() > MAX_REVIEW_COMMANDS
        || commands.iter().any(|command| command.trim().is_empty())
    {
        return Ok(None);
    }
    let commands_sha256 = digest(&serde_json::to_vec(&commands)?);
    let evidence = AppVerification {
        task_uid: task_uid.to_owned(),
        verified_head: head.to_owned(),
        report_sha256: digest(report.as_bytes()),
        successful_commands: commands,
        successful_commands_sha256: commands_sha256,
    };
    anyhow::ensure!(
        serde_json::to_vec(&evidence)?.len() <= super::super::super::MAX_EVIDENCE_ITEM,
        "application verification evidence exceeds the review bound"
    );
    Ok(Some(evidence))
}

pub(in crate::core::implementation::code_review) fn retry_evidence_hash(
    app_verification: Option<&AppVerification>,
) -> anyhow::Result<String> {
    let application_outcomes = app_verification.map(|evidence| {
        (
            evidence.task_uid.as_str(),
            evidence.verified_head.as_str(),
            evidence.successful_commands_sha256.as_str(),
        )
    });
    Ok(digest(&serde_json::to_vec(&application_outcomes)?))
}

pub(in crate::core::implementation::code_review) fn review_summary(
    head: &str,
    report: &str,
    app_verification: Option<&AppVerification>,
    checklist_bindings: &[super::super::checklist_binding::NewTestBinding],
) -> anyhow::Result<String> {
    let common = serde_json::json!({
        "verified_task_head": head,
        "verified_report_sha256": digest(report.as_bytes()),
        "checklist_test_bindings": checklist_bindings,
    });
    let summary = match app_verification {
        Some(evidence) => serde_json::json!({
            "verified_task_head": head,
            "verified_report_sha256": digest(report.as_bytes()),
            "successful_commands": evidence.successful_commands.clone(),
            "successful_commands_sha256": evidence.successful_commands_sha256.clone(),
            "application_results": "The bound report records these application-validated successful commands.",
            "checklist_test_bindings": checklist_bindings,
        }),
        None => {
            let mut summary = common;
            summary["application_check_results"] = serde_json::json!(
                "Not present in a structured app report; worker narrative does not prove command success."
            );
            summary
        }
    };
    Ok(serde_json::to_string(&summary)?)
}
