use crate::{
    core::lifecycle::TaskRecord,
    runtime_qa::{QaOutcome, QaRunMode, QaRunRequestV1, RuntimeQaStore},
};
use sha2::Digest as _;

pub(crate) fn revision_window_is_current(
    dispatch_task_revision: Option<u64>,
    proposal_task_revision: u64,
    current_task_revision: u64,
) -> bool {
    dispatch_task_revision == Some(proposal_task_revision)
        && proposal_task_revision.checked_add(2) == Some(current_task_revision)
}

fn scenario_hashes_match(report: &str, approved: &str, proposal: &str) -> bool {
    report == approved && approved == proposal
}

pub(crate) fn validated_incomplete_report_context(
    store: &RuntimeQaStore,
    task: &TaskRecord,
    request: &QaRunRequestV1,
    proposal: &crate::runtime_qa::QaScenarioProposalV1,
    approved_scenario_sha256: &str,
) -> Result<String, String> {
    let state = task.qa_execution.as_ref().ok_or("Missing QA state")?;
    if !state.has_blocked_incomplete_report()
        || state.request.as_ref() != Some(request)
        || request.mode != QaRunMode::Production
        || request.relevant_platforms != [crate::runtime_qa::QaPlatform::LinuxDesktop]
        || request.workflow_subject.is_some()
    {
        return Err(
            "only the exact blocked production Linux Desktop Incomplete report can be revised"
                .into(),
        );
    }
    let (saved, scenarios, evidence, report) = store.load_current_run(&request.qa_run_id)?;
    let report_sha256 = format!(
        "{:x}",
        sha2::Sha256::digest(serde_json::to_vec(&report).map_err(|error| error.to_string())?)
    );
    let evidence_sha256 = evidence.sha256()?;
    if saved != *request
        || report.run_id != request.qa_run_id
        || report.outcome != QaOutcome::Incomplete
        || proposal.qa_run_id != request.qa_run_id
        || proposal.scenario_sha256 != crate::runtime_qa::scenario_set_sha256(&proposal.scenarios)?
        || report.scenario_set_sha256 != crate::runtime_qa::scenario_set_sha256(&scenarios)?
        || !scenario_hashes_match(
            &report.scenario_set_sha256,
            approved_scenario_sha256,
            &proposal.scenario_sha256,
        )
        || state.result_sha256.as_deref() != Some(report_sha256.as_str())
        || state.evidence_manifest_sha256.as_deref() != Some(evidence_sha256.as_str())
    {
        return Err(
            "the recorded Incomplete report no longer matches this exact request and evidence"
                .into(),
        );
    }

    let dispositions = store.load_dispositions(&request.qa_run_id)?;
    let blocking_findings = report
        .findings
        .iter()
        .filter(|finding| finding.blocking)
        .collect::<Vec<_>>();
    if blocking_findings.iter().any(|finding| {
        !dispositions
            .iter()
            .any(|disposition| disposition.finding_id == finding.finding_uid)
    }) {
        return Err(
            "a blocking finding from the Incomplete report has no retained disposition".into(),
        );
    }
    let blocking_findings = blocking_findings
        .iter()
        .map(|finding| {
            let disposition = dispositions
                .iter()
                .find(|item| item.finding_id == finding.finding_uid)
                .expect("blocking finding disposition was checked above");
            serde_json::json!({
                "id": finding.finding_uid,
                "requirements": finding.requirement_uids,
                "actual": finding.actual,
                "disposition_kind": disposition.kind,
                "disposition_status": disposition.status,
            })
        })
        .collect::<Vec<_>>();
    let untested_criteria = report
        .review_coverage
        .iter()
        .filter(|coverage| coverage.status == crate::runtime_qa::QaReviewCoverageStatusV1::Untested)
        .map(|coverage| coverage.requirement_id.clone())
        .collect::<Vec<_>>();
    let context = serde_json::json!({
        "prior_run": request.qa_run_id,
        "prior_proposal": proposal.proposal_sha256()?,
        "prior_result": report_sha256,
        "prior_evidence": evidence_sha256,
        "blocking_findings": blocking_findings,
        "untested_criteria": untested_criteria,
    });
    let context = serde_json::to_string(&context).map_err(|error| error.to_string())?;
    if context.len()
        > crate::runtime_qa::scenario_synthesis::QaScenarioSourceEvidenceV1::MAX_FEEDBACK_SOURCE_BYTES
    {
        return Err("Incomplete report revision context exceeds the existing 4096-byte feedback bound".into());
    }
    Ok(context)
}

#[cfg(test)]
mod tests {
    use super::{revision_window_is_current, scenario_hashes_match};

    #[test]
    fn incomplete_report_revision_requires_exact_dispatch_to_block_transition() {
        assert!(revision_window_is_current(Some(38), 38, 40));
        assert!(!revision_window_is_current(Some(38), 38, 39));
        assert!(!revision_window_is_current(Some(38), 38, 41));
        assert!(!revision_window_is_current(Some(37), 38, 40));
        assert!(!revision_window_is_current(None, 38, 40));
        assert!(!revision_window_is_current(Some(u64::MAX), u64::MAX, 0));
    }

    #[test]
    fn incomplete_report_revision_requires_one_scenario_hash_across_report_approval_and_proposal() {
        assert!(scenario_hashes_match("a", "a", "a"));
        assert!(!scenario_hashes_match("a", "b", "a"));
        assert!(!scenario_hashes_match("a", "a", "b"));
        assert!(!scenario_hashes_match("b", "a", "a"));
    }
}
