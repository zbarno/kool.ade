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

pub(in crate::core::implementation::code_review) fn requirements(
    ticket: &str,
    task_uid: &str,
) -> Vec<String> {
    requirement_matrix(ticket, task_uid)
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
        serde_json::to_vec(&evidence)?.len() <= super::super::MAX_EVIDENCE_ITEM,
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

#[cfg(test)]
mod tests {
    use super::*;

    fn complete_report(commands: Vec<String>) -> String {
        serde_json::json!({
            "status": "complete", "blocker_disposition": "none", "summary": "complete",
            "acceptance_criteria": [{"criterion":"Meet REQ-003", "evidence":"implemented"}],
            "verification": commands, "remaining": []
        })
        .to_string()
    }

    #[test]
    fn plain_ticket_acceptance_bullets_keep_their_exact_scoped_ids() {
        let ticket = "## Internal notes\n- [ ] Do not treat as acceptance\n## Acceptance criteria\n- Meet REQ-003 in full\n- Keep the task local";
        assert_eq!(
            requirements(ticket, "runtime-task-id"),
            ["Meet REQ-003 in full", "Keep the task local"]
        );
    }

    #[test]
    fn bound_report_supplies_the_complete_application_command_list() {
        let commands = vec![
            "fixture-command-a".into(),
            "fixture-command-b".into(),
            "fixture-command-c".into(),
            "fixture-command-d".into(),
            "fixture-command-e".into(),
            "fixture-command-f".into(),
        ];
        let report = complete_report(commands.clone());
        let evidence = from_bound_report("runtime-task-id", "verified-head", &report)
            .unwrap()
            .unwrap();
        assert_eq!(evidence.task_uid, "runtime-task-id");
        assert_eq!(evidence.verified_head, "verified-head");
        assert_eq!(evidence.successful_commands, commands);
        assert_eq!(evidence.report_sha256, digest(report.as_bytes()));
        assert!(evidence.successful_commands_sha256.len() == 64);
    }

    #[test]
    fn retry_evidence_hash_changes_only_with_review_evidence() {
        let report = complete_report(vec!["cargo test".into()]);
        let evidence = from_bound_report("task", "head", &report).unwrap().unwrap();
        let same = retry_evidence_hash(Some(&evidence)).unwrap();
        let narrative_only = report.replace(
            "\"summary\":\"complete\"",
            "\"summary\":\"updated narrative\"",
        );
        let narrative_evidence = from_bound_report("task", "head", &narrative_only)
            .unwrap()
            .unwrap();
        assert_eq!(
            same,
            retry_evidence_hash(Some(&narrative_evidence)).unwrap()
        );
        let updated_commands = complete_report(vec!["cargo clippy".into()]);
        let updated_evidence = from_bound_report("task", "head", &updated_commands)
            .unwrap()
            .unwrap();
        let changed = retry_evidence_hash(Some(&updated_evidence)).unwrap();
        assert_eq!(same, retry_evidence_hash(Some(&evidence)).unwrap());
        assert_ne!(same, changed);
    }

    #[test]
    fn legacy_unstructured_report_has_no_application_success_claims() {
        assert!(
            from_bound_report("task", "head", "legacy report text")
                .unwrap()
                .is_none()
        );
    }
}
