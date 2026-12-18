use crate::core::lifecycle::TaskRecord;
use std::path::Path;

use crate::core::implementation::code_review::CodeReviewReceiptV1;

#[path = "production_evidence_current.rs"]
pub(super) mod current;

pub(super) const IMPLEMENTED_SOURCE: &str = r#"pub fn normalize(value: &str) -> String {
    value.trim().to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use super::normalize;

    #[test]
    fn synthetic_test_0() {
        assert_eq!(normalize(" A "), "a");
    }

    #[test]
    fn synthetic_test_1() {
        assert_eq!(normalize(""), "");
    }
}
"#;

#[derive(Clone, Copy)]
pub(super) enum Followup {
    Rejections,
    CurrentBlockers,
}

// Production boundary: bind lifecycle state, task documents, review receipt,
// and checklist evidence across local stores and Git. A unit test cannot prove
// those disk and repository bindings together. Uses temporary local Git and
// PlanningStore fixtures; no Docker or network; setup is a small repository.
#[test]
fn production_evidence_binds_disk_state_repository_author_receipt_and_pairs() {
    super::production_evidence(Followup::Rejections);
}

// Production boundary: validate app current-blocker projection against the
// persisted exact blocker set and assigned dispositions. A unit test cannot
// prove the ticket, owner, receipt, app state, and planning records agree.
// Uses the same temporary local fixtures; no Docker or network; setup is small.
#[test]
fn production_evidence_projects_the_complete_current_blocker_set() {
    super::production_evidence(Followup::CurrentBlockers);
}

pub(super) fn assert_evidence(
    evidence: &super::super::super::FailedChecklistEvidence,
    receipt: &CodeReviewReceiptV1,
    plan: &crate::core::lifecycle::CorrectivePlanV1,
) {
    let items = &plan.items;
    let mut expected_pairs = vec![
        ("finding-a".into(), items[0].item_uid.clone()),
        ("finding-b".into(), items[1].item_uid.clone()),
        ("finding-b".into(), items[0].item_uid.clone()),
    ];
    expected_pairs.sort();
    assert_eq!(evidence.pairs, expected_pairs);
    assert_eq!(
        evidence.review_sha256,
        crate::core::implementation::code_review::digest(&serde_json::to_vec(receipt).unwrap())
    );
}

pub(super) fn record_terminal_review(
    planning_store: &crate::artifacts::planning_store::PlanningStore,
    task: &TaskRecord,
    receipt: &CodeReviewReceiptV1,
    reviewed_head_sha: &str,
) -> TaskRecord {
    use crate::core::lifecycle::{LifecycleStore, TaskEvent};

    let lifecycle = LifecycleStore::new(planning_store);
    let reviewed = lifecycle
        .apply_task_event(
            &task.task_uid,
            task.revision,
            &uuid::Uuid::new_v4().to_string(),
            TaskEvent::ImplementationFinished {
                code_sha256: receipt.diff_hash.clone(),
            },
        )
        .unwrap();
    let receipt_bytes = serde_json::to_vec(receipt).unwrap();
    let review_sha256 = crate::core::implementation::code_review::digest(&receipt_bytes);
    let latest_prior_time = task
        .review_history
        .iter()
        .map(|review| review.recorded_at_unix_ms)
        .chain(std::iter::once(
            task.consolidated_repair
                .as_ref()
                .unwrap()
                .direction_created_at_unix_ms,
        ))
        .max()
        .unwrap();
    let reviewer_run_id = receipt.reviewer_run_id.clone();
    let reviewer_session_id = receipt.reviewer_session_id.clone();
    assert!(task.review_history.iter().all(|prior| {
        prior.reviewer_run_id.as_deref() != Some(reviewer_run_id.as_str())
            && prior.reviewer_session_id.as_deref() != Some(reviewer_session_id.as_str())
    }));
    let receipt_uid = uuid::Uuid::new_v5(
        &uuid::Uuid::parse_str(&task.task_uid).unwrap(),
        format!(
            "code-review-receipt:v1:{}:{reviewer_run_id}",
            receipt.subject_hash
        )
        .as_bytes(),
    )
    .hyphenated()
    .to_string();
    let mut lifecycle_receipt =
        super::super::fixtures::gate(receipt, &receipt_uid, &receipt.diff_hash);
    lifecycle_receipt.subject_uid = task.task_uid.clone();
    lifecycle_receipt.recorded_at_unix_ms = latest_prior_time + 1;
    lifecycle_receipt.evidence_refs = receipt.evidence_ids.clone();
    lifecycle_receipt.evidence_refs.extend([
        "review-checklist-evidence:v1".into(),
        format!("review-receipt-sha256:{review_sha256}"),
    ]);
    assert!(lifecycle_receipt.validate().is_ok());
    let corrective_plan = task.corrective_plan.as_ref().unwrap();
    assert_ne!(
        receipt.subject_hash,
        corrective_plan.rejected_subject_sha256
    );
    assert!(
        corrective_plan
            .prior_review_bindings
            .iter()
            .all(|binding| binding.review_subject_sha256 != receipt.subject_hash)
    );
    lifecycle
        .apply_task_event(
            &reviewed.task_uid,
            reviewed.revision,
            &uuid::Uuid::new_v4().to_string(),
            TaskEvent::CodeReview {
                receipt: lifecycle_receipt,
                reviewed_head_sha: reviewed_head_sha.into(),
                review_subject_sha256: receipt.subject_hash.clone(),
            },
        )
        .unwrap()
}

#[allow(clippy::too_many_arguments)]
pub(super) fn verify_rejections(
    planning_store: &crate::artifacts::planning_store::PlanningStore,
    planning_root: &Path,
    ticket: &str,
    ticket_document: &[u8],
    task: &TaskRecord,
    state_dir: &Path,
    source_path: &Path,
    task_repo: &Path,
    receipt: &CodeReviewReceiptV1,
) {
    let moved_ticket = "planning/tasks/synthetic-batch/002-synthetic-task.md";
    super::super::relocation::verify_moved_ticket_and_rejections(
        planning_store,
        planning_root,
        ticket,
        moved_ticket,
        ticket_document,
        task,
        state_dir,
    );

    std::fs::write(source_path, "mutated tracked file\n").unwrap();
    assert!(
        crate::core::implementation::failed_checklist_evidence(planning_store, moved_ticket, task,)
            .is_err()
    );
    std::fs::write(source_path, IMPLEMENTED_SOURCE).unwrap();
    std::fs::write(
        task_repo.join("untracked.txt"),
        "synthetic untracked data\n",
    )
    .unwrap();
    assert!(
        crate::core::implementation::failed_checklist_evidence(planning_store, moved_ticket, task,)
            .is_err()
    );
    std::fs::remove_file(task_repo.join("untracked.txt")).unwrap();

    let mut changed = receipt.clone();
    changed.verdict.outcome = Some(crate::harness::prompt_catalog::ReviewOutcomeV1::Pass);
    std::fs::write(
        state_dir.join("code-review-v1.json"),
        serde_json::to_vec(&changed).unwrap(),
    )
    .unwrap();
    assert!(
        crate::core::implementation::failed_checklist_evidence(planning_store, moved_ticket, task,)
            .is_err()
    );
}

pub(super) fn safe_failure_stage(error: &anyhow::Error) -> &'static str {
    const STAGES: &[&str] = &[
        "task-phase-and-pr-state",
        "active-corrective-plan",
        "active-repair-authorization",
        "plan-task-spec-and-approval-binding",
        "consumed-authorization-and-distinct-planning-identity",
        "planning-item-identity",
        "saved-state-directory",
        "saved-state-regular-file",
        "saved-state-ticket-and-review-binding",
        "assigned-clone-path-and-branch",
        "verified-head-present",
        "verified-head-and-branch-match-git",
        "assigned-clone-is-clean",
        "head-differs-from-rejected-head",
        "saved-review-receipt",
        "manager-review-summary",
        "latest-review-gate",
        "feature-identity",
        "lifecycle-task-identity",
        "receipt-gate-identity-review-author-and-disk-bindings",
        "receipt-evidence-reference-manifest",
        "bound-author-report",
        "application-verification-evidence-binding",
        "complete-generated-checklist-report-bindings",
        "adopted-checklist-latest-review",
        "current-repair-authorization-consumed",
    ];
    error
        .chain()
        .find_map(|cause| {
            let message = cause.to_string();
            STAGES
                .iter()
                .copied()
                .find(|stage| message == format!("failed-checklist stage: {stage}"))
        })
        .unwrap_or("non-state validation or I/O failure")
}
