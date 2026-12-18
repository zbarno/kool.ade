use super::load_receipt;
use sha2::{Digest, Sha256};
use std::path::Path;

#[derive(Clone, Debug)]
pub(crate) struct ManagerCodeReviewFindings {
    pub(crate) task_uid: String,
    pub(crate) subject_hash: String,
    pub(crate) diff_hash: String,
    pub(crate) head_sha: String,
    pub(crate) prompt_hash: String,
    pub(crate) reviewer_run_id: String,
    pub(crate) reviewer_session_id: String,
    pub(crate) author_run_id: String,
    pub(crate) author_session_id: String,
    pub(crate) pass: bool,
    pub(crate) outcome: Option<crate::harness::prompt_catalog::ReviewOutcomeV1>,
    pub(crate) coverage: Vec<crate::harness::prompt_catalog::CoverageV1>,
    pub(crate) untested: Vec<String>,
    pub(crate) examined_files: Vec<String>,
    pub(crate) tested_evidence_ids: Vec<String>,
    pub(crate) unexamined_areas: Vec<String>,
    pub(crate) findings: Vec<crate::harness::prompt_catalog::ReviewFindingV1>,
}

pub(crate) fn finding_fingerprint(
    finding: &crate::harness::prompt_catalog::ReviewFindingV1,
) -> String {
    let file = finding.location_detail.as_ref().map_or_else(
        || {
            finding
                .location
                .split_once(':')
                .map_or(finding.location.as_str(), |(file, _)| file)
                .trim()
        },
        |location| location.file.trim(),
    );
    let symptom = finding
        .repro
        .as_deref()
        .filter(|text| !text.trim().is_empty())
        .unwrap_or(&finding.proposed_correction)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    let normalized = format!(
        "code-review-finding-v1\0{:?}\0{}\0{}\0{}",
        finding.kind,
        finding.requirement.trim().to_lowercase(),
        file.to_lowercase(),
        symptom
    );
    format!("{:x}", Sha256::digest(normalized.as_bytes()))
}

pub(crate) fn receipt_binding(summary: &ManagerCodeReviewFindings) -> String {
    let receipt_details = format!(
        "{:?}",
        (
            summary.pass,
            &summary.outcome,
            &summary.coverage,
            &summary.untested,
            &summary.examined_files,
            &summary.tested_evidence_ids,
            &summary.unexamined_areas,
            &summary.findings,
        )
    );
    let identity = format!(
        "{}\0{}\0{}\0{}\0{}\0{}\0{}\0{}\0{}\0{}",
        summary.task_uid,
        summary.subject_hash,
        summary.diff_hash,
        summary.head_sha,
        summary.prompt_hash,
        summary.reviewer_run_id,
        summary.reviewer_session_id,
        summary.author_run_id,
        summary.author_session_id,
        receipt_details,
    );
    format!("{:x}", Sha256::digest(identity.as_bytes()))
}

/// Load findings from the validated receipt for the task's current verified head.
pub(crate) fn manager_findings_for_task(
    repo: &Path,
    ticket: &str,
    task_uid: &str,
) -> anyhow::Result<Option<ManagerCodeReviewFindings>> {
    let dir = super::super::state_paths::state_dir_for_task(repo, ticket, Some(task_uid))?;
    if !dir.join("state.json").is_file() {
        return Ok(None);
    }
    let state = super::super::read_state_file(&dir.join("state.json"))?;
    anyhow::ensure!(
        state.task_uid.as_deref() == Some(task_uid),
        "implementation record has a different task identity"
    );
    let Some(receipt) = load_receipt(&dir, task_uid)? else {
        return Ok(None);
    };
    if state.verified_head.as_deref() != Some(receipt.head_sha.as_str()) {
        return Ok(None);
    }
    Ok(Some(ManagerCodeReviewFindings {
        task_uid: receipt.task_uid,
        subject_hash: receipt.subject_hash,
        diff_hash: receipt.diff_hash,
        head_sha: receipt.head_sha,
        prompt_hash: receipt.prompt.identity_sha256(),
        reviewer_run_id: receipt.reviewer_run_id,
        reviewer_session_id: receipt.reviewer_session_id,
        author_run_id: receipt.author_run_id,
        author_session_id: receipt.author_session_id,
        pass: receipt.verdict.pass,
        outcome: receipt.verdict.outcome,
        coverage: receipt.verdict.coverage,
        untested: receipt.verdict.untested,
        examined_files: receipt.verdict.examined_files,
        tested_evidence_ids: receipt.verdict.tested_evidence_ids,
        unexamined_areas: receipt.verdict.unexamined_areas,
        findings: receipt.verdict.findings,
    }))
}

/// Load the original rejected review receipt after an authorized corrective run
/// has moved the implementation to a newer verified head.
pub(crate) fn manager_findings_for_interrupted_repair(
    repo: &Path,
    ticket: &str,
    task_uid: &str,
    review: &crate::core::lifecycle::GateReceipt,
    authorized_head: &str,
    authorized_subject: &str,
    authorized_diff: &str,
) -> anyhow::Result<Option<ManagerCodeReviewFindings>> {
    let dir = super::super::state_paths::state_dir_for_task(repo, ticket, Some(task_uid))?;
    if !dir.join("state.json").is_file() {
        return Ok(None);
    }
    let state = super::super::read_state_file(&dir.join("state.json"))?;
    anyhow::ensure!(
        state.task_uid.as_deref() == Some(task_uid),
        "implementation record has a different task identity"
    );
    let Some(current_head) = state.verified_head.as_deref() else {
        return Ok(None);
    };
    if current_head == authorized_head {
        return Ok(None);
    }
    let Some(receipt) = load_receipt(&dir, task_uid)? else {
        return Ok(None);
    };
    let summary = ManagerCodeReviewFindings {
        task_uid: receipt.task_uid,
        subject_hash: receipt.subject_hash,
        diff_hash: receipt.diff_hash,
        head_sha: receipt.head_sha,
        prompt_hash: receipt.prompt.identity_sha256(),
        reviewer_run_id: receipt.reviewer_run_id,
        reviewer_session_id: receipt.reviewer_session_id,
        author_run_id: receipt.author_run_id,
        author_session_id: receipt.author_session_id,
        pass: receipt.verdict.pass,
        outcome: receipt.verdict.outcome,
        coverage: receipt.verdict.coverage,
        untested: receipt.verdict.untested,
        examined_files: receipt.verdict.examined_files,
        tested_evidence_ids: receipt.verdict.tested_evidence_ids,
        unexamined_areas: receipt.verdict.unexamined_areas,
        findings: receipt.verdict.findings,
    };
    if !historical_receipt_matches(
        &summary,
        review,
        current_head,
        authorized_head,
        authorized_subject,
        authorized_diff,
    ) {
        return Ok(None);
    }
    Ok(Some(summary))
}

fn historical_receipt_matches(
    summary: &ManagerCodeReviewFindings,
    review: &crate::core::lifecycle::GateReceipt,
    current_head: &str,
    authorized_head: &str,
    authorized_subject: &str,
    authorized_diff: &str,
) -> bool {
    current_head != authorized_head
        && summary.head_sha == authorized_head
        && summary.subject_hash == authorized_subject
        && summary.diff_hash == authorized_diff
        && review.actor == crate::core::lifecycle::GateActor::IndependentReviewer
        && review.decision == crate::core::lifecycle::GateDecision::ChangesRequested
        && review.subject_sha256 == authorized_diff
        && review.author_run_id.as_deref() == Some(summary.author_run_id.as_str())
        && review.author_session_id.as_deref() == Some(summary.author_session_id.as_str())
        && review.reviewer_run_id.as_deref() == Some(summary.reviewer_run_id.as_str())
        && review.reviewer_session_id.as_deref() == Some(summary.reviewer_session_id.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn historical_rejection_accepts_only_the_bound_old_receipt() {
        use crate::core::lifecycle::{GateActor, GateDecision, GateReceipt};

        let summary = ManagerCodeReviewFindings {
            task_uid: "planning-task".into(),
            subject_hash: "subject".into(),
            diff_hash: "diff".into(),
            head_sha: "old-head".into(),
            prompt_hash: "prompt".into(),
            reviewer_run_id: "reviewer-run".into(),
            reviewer_session_id: "reviewer-session".into(),
            author_run_id: "author-run".into(),
            author_session_id: "author-session".into(),
            pass: false,
            outcome: None,
            coverage: Vec::new(),
            untested: Vec::new(),
            examined_files: Vec::new(),
            tested_evidence_ids: Vec::new(),
            unexamined_areas: Vec::new(),
            findings: Vec::new(),
        };
        let review = GateReceipt {
            receipt_uid: "review-receipt".into(),
            subject_uid: "lifecycle-task".into(),
            subject_sha256: "diff".into(),
            actor: GateActor::IndependentReviewer,
            decision: GateDecision::ChangesRequested,
            recorded_at_unix_ms: 1,
            evidence_refs: Vec::new(),
            prompt_sha256: None,
            prompt_manifest: None,
            reviewer_run_id: Some("reviewer-run".into()),
            reviewer_session_id: Some("reviewer-session".into()),
            author_run_id: Some("author-run".into()),
            author_session_id: Some("author-session".into()),
        };
        assert!(historical_receipt_matches(
            &summary, &review, "new-head", "old-head", "subject", "diff"
        ));
        assert!(!historical_receipt_matches(
            &summary,
            &review,
            "new-head",
            "other-head",
            "subject",
            "diff"
        ));
        let mut changed_identity = review;
        changed_identity.author_run_id = Some("different-run".into());
        assert!(!historical_receipt_matches(
            &summary,
            &changed_identity,
            "new-head",
            "old-head",
            "subject",
            "diff"
        ));
    }
}

#[cfg(test)]
mod binding_tests;
