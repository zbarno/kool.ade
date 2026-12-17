use super::*;
use crate::core::planning_work::{CodeReviewFindingDispositionV1, Work};
use std::{path::Path, process::Command};

fn context() -> ManagerRepairContextV1 {
    ManagerRepairContextV1 {
        work_id: "00000000-0000-4000-8000-000000000001".into(),
        task_uid: "00000000-0000-4000-8000-000000000002".into(),
        finding_id: "finding-17".into(),
        finding_fingerprint: Some("c".repeat(64)),
        reviewed_subject_hash: "a".repeat(64),
        reviewed_head_sha: "b".repeat(40),
        evidence_ref: "code-review-finding:0123456789abcdef01234567".into(),
        manager_reason: "The finding identifies a concrete missing acceptance criterion.".into(),
        finding_record: "Blocking correctness issue in src/lib.rs".into(),
        reviewed_receipt_binding: None,
        code_review_findings: Vec::new(),
    }
}

#[test]
fn resolution_requires_fresh_review_of_the_new_current_head_and_subject() {
    let context = context();
    let new_head = "c".repeat(40);
    let new_subject = "d".repeat(64);
    assert!(review_matches_new_head(
        &context,
        &new_head,
        &new_subject,
        Some(&new_head),
        Some(&new_subject),
    ));
    assert!(!review_matches_new_head(
        &context,
        &context.reviewed_head_sha,
        &new_subject,
        Some(&context.reviewed_head_sha),
        Some(&new_subject),
    ));
    assert!(!review_matches_new_head(
        &context,
        &new_head,
        &new_subject,
        Some(&context.reviewed_head_sha),
        Some(&new_subject),
    ));
}

#[test]
fn completion_rollback_preserves_current_record_revision_metadata() {
    let mut original = Work::new(
        "repair:one".into(),
        "Repair finding".into(),
        "Assigned repair".into(),
        "Assigned".into(),
    );
    original.record_revision = 4;
    original.record_baseline = Some("before-save".into());
    let mut persisted = original.clone();
    persisted.status = WorkStatus::Done;
    persisted.record_revision = 5;
    persisted.record_baseline = Some("after-save".into());

    restore_completion_work(&mut persisted, &original);

    assert_eq!(persisted.status, original.status);
    assert_eq!(persisted.record_revision, 5);
    assert_eq!(persisted.record_baseline.as_deref(), Some("after-save"));
}

#[test]
fn recovery_accepts_only_outcomes_bound_to_the_same_fresh_review_receipt() {
    let context = context();
    let receipt_binding = "e".repeat(64);
    let mut review = crate::core::implementation::ManagerCodeReviewFindings {
        task_uid: context.task_uid.clone(),
        subject_hash: "d".repeat(64),
        diff_hash: "f".repeat(64),
        head_sha: "1".repeat(40),
        prompt_hash: "a".repeat(64),
        reviewer_run_id: "review-run".into(),
        reviewer_session_id: "review-session".into(),
        author_run_id: "author-run".into(),
        author_session_id: "author-session".into(),
        pass: true,
        outcome: Some(crate::harness::prompt_catalog::ReviewOutcomeV1::Pass),
        coverage: Vec::new(),
        untested: Vec::new(),
        examined_files: Vec::new(),
        tested_evidence_ids: Vec::new(),
        unexamined_areas: Vec::new(),
        findings: Vec::new(),
    };
    let mut work = Work::new(
        String::new(),
        "Code review repair".into(),
        "Repair finding".into(),
        "Resolved".into(),
    );
    work.uid = context.work_id.clone();
    work.kind = WorkKind::CodeReviewDisposition;
    work.status = WorkStatus::Done;
    work.parent_uid = Some(context.task_uid.clone());
    work.code_review_disposition = Some(CodeReviewFindingDispositionV1 {
        finding_id: context.finding_id.clone(),
        subject_hash: context.reviewed_subject_hash.clone(),
        scope: Some(crate::harness::prompt_catalog::FindingScopeV1::Blocking),
        finding_fingerprint: context.finding_fingerprint.clone(),
        occurrence_count: 1,
        arbitration_attempts: 0,
        status: CodeReviewDispositionStatusV1::Resolved,
        decision_reason: context.manager_reason.clone(),
        owner_work_id: context.work_id.clone(),
        evidence_ref: context.evidence_ref.clone(),
        receipt_binding: Some(receipt_binding.clone()),
    });

    assert!(completion_outcomes_already_applied(
        std::slice::from_ref(&work),
        &context,
        &review,
        &receipt_binding,
    ));
    work.code_review_disposition
        .as_mut()
        .unwrap()
        .receipt_binding = Some("b".repeat(64));
    assert!(!completion_outcomes_already_applied(
        std::slice::from_ref(&work),
        &context,
        &review,
        &receipt_binding,
    ));

    review.pass = false;
    work.status = WorkStatus::NeedsAttention;
    work.code_review_disposition.as_mut().unwrap().status = CodeReviewDispositionStatusV1::Open;
    work.code_review_disposition
        .as_mut()
        .unwrap()
        .receipt_binding = Some(receipt_binding.clone());
    assert!(completion_outcomes_already_applied(
        std::slice::from_ref(&work),
        &context,
        &review,
        &receipt_binding,
    ));
}

#[test]
fn repair_is_not_resolved_when_the_same_finding_returns_with_a_new_id() {
    let mut prior_finding = crate::harness::prompt_catalog::ReviewFindingV1 {
        id: "original-reviewer-id".into(),
        requirement: "AC-4".into(),
        location_detail: None,
        rationale: String::new(),
        affected_requirement_ids: Vec::new(),
        suggested_action: None,
        severity: crate::harness::prompt_catalog::Severity::High,
        kind: crate::harness::prompt_catalog::FindingKind::Correctness,
        scope: Some(crate::harness::prompt_catalog::FindingScopeV1::Blocking),
        location: "src/worker.rs:23".into(),
        evidence: vec!["diff-1".into()],
        repro: Some("The worker accepts a stale task lease after restart.".into()),
        proposed_correction: "Reject stale leases.".into(),
    };
    let fingerprint = crate::core::implementation::finding_fingerprint(&prior_finding);
    prior_finding.location = "src/worker.rs:91".into();
    prior_finding.id = "reviewer-generated-new-id".into();
    let context = ManagerRepairContextV1 {
        finding_fingerprint: Some(fingerprint),
        ..context()
    };
    let finding = crate::harness::prompt_catalog::ReviewFindingV1 { ..prior_finding };
    let review = crate::core::implementation::ManagerCodeReviewFindings {
        task_uid: context.task_uid.clone(),
        subject_hash: "d".repeat(64),
        diff_hash: "e".repeat(64),
        head_sha: "f".repeat(40),
        prompt_hash: "a".repeat(64),
        reviewer_run_id: "reviewer-run".into(),
        reviewer_session_id: "reviewer-session".into(),
        author_run_id: "author-run".into(),
        author_session_id: "author-session".into(),
        pass: true,
        outcome: Some(crate::harness::prompt_catalog::ReviewOutcomeV1::Pass),
        coverage: Vec::new(),
        untested: Vec::new(),
        examined_files: Vec::new(),
        tested_evidence_ids: Vec::new(),
        unexamined_areas: Vec::new(),
        findings: vec![finding],
    };
    assert!(!repair_finding_identity_resolved(
        &context.finding_id,
        context.finding_fingerprint.as_deref(),
        &review,
    ));
}

#[test]
fn batched_completion_checks_each_finding_identity_and_fingerprint_independently() {
    let mut first = crate::harness::prompt_catalog::ReviewFindingV1 {
        id: "finding-a".into(),
        requirement: "REQ-A".into(),
        location_detail: None,
        rationale: "A remains".into(),
        affected_requirement_ids: Vec::new(),
        suggested_action: None,
        severity: crate::harness::prompt_catalog::Severity::High,
        kind: crate::harness::prompt_catalog::FindingKind::Correctness,
        scope: Some(crate::harness::prompt_catalog::FindingScopeV1::Blocking),
        location: "src/a.rs:1".into(),
        evidence: vec!["diff-a".into()],
        repro: None,
        proposed_correction: "Fix A".into(),
    };
    let first_fingerprint = crate::core::implementation::finding_fingerprint(&first);
    let second_fingerprint = "d".repeat(64);
    let review = crate::core::implementation::ManagerCodeReviewFindings {
        task_uid: "task".into(),
        subject_hash: "a".repeat(64),
        diff_hash: "b".repeat(64),
        head_sha: "c".repeat(40),
        prompt_hash: "e".repeat(64),
        reviewer_run_id: "r".into(),
        reviewer_session_id: "rs".into(),
        author_run_id: "a".into(),
        author_session_id: "as".into(),
        pass: true,
        outcome: Some(crate::harness::prompt_catalog::ReviewOutcomeV1::Pass),
        coverage: Vec::new(),
        untested: Vec::new(),
        examined_files: Vec::new(),
        tested_evidence_ids: Vec::new(),
        unexamined_areas: Vec::new(),
        findings: vec![first.clone()],
    };
    assert!(!repair_finding_identity_resolved(
        "finding-a",
        Some(&first_fingerprint),
        &review
    ));
    assert!(repair_finding_identity_resolved(
        "finding-b",
        Some(&second_fingerprint),
        &review
    ));
    let mut partial = review.clone();
    partial.pass = false;
    partial.findings.clear();
    assert!(!repair_finding_identity_resolved(
        "finding-b",
        Some(&second_fingerprint),
        &partial
    ));
    first.id = "renamed-a".into();
    let renamed = crate::harness::prompt_catalog::ReviewFindingV1 { ..first };
    let mut changed = review;
    changed.findings = vec![renamed];
    assert!(!repair_finding_identity_resolved(
        "finding-b",
        Some(&first_fingerprint),
        &changed
    ));
}

#[test]
fn missing_review_receipt_moves_repair_work_to_needs_attention() {
    let temp = tempfile::tempdir().unwrap();
    init_git(temp.path());
    let mut project = crate::app::session::test_support::project_from(temp.path());
    let context = context();
    let mut work = Work::new(
        String::new(),
        "Code review repair".into(),
        "Repair the blocking finding".into(),
        "Assigned by Manager".into(),
    );
    work.uid = context.work_id.clone();
    work.kind = WorkKind::CodeReviewDisposition;
    work.status = WorkStatus::InProgress;
    work.parent_uid = Some(context.task_uid.clone());
    work.code_review_disposition = Some(CodeReviewFindingDispositionV1 {
        finding_id: context.finding_id.clone(),
        subject_hash: context.reviewed_subject_hash.clone(),
        scope: Some(crate::harness::prompt_catalog::FindingScopeV1::Blocking),
        finding_fingerprint: context.finding_fingerprint.clone(),
        occurrence_count: 1,
        arbitration_attempts: 0,
        status: CodeReviewDispositionStatusV1::AssignedRepair,
        decision_reason: context.manager_reason.clone(),
        owner_work_id: context.work_id.clone(),
        evidence_ref: context.evidence_ref.clone(),
        receipt_binding: None,
    });
    project.planning_work.push(work);

    mark_attention(
        &mut project,
        &context,
        "The worker completed without a validated independent review receipt for its current head.",
    );

    assert_eq!(project.planning_work[0].status, WorkStatus::NeedsAttention);
    assert!(
        project.planning_work[0]
            .detail
            .contains("without a validated")
    );
}

#[test]
fn recovery_keeps_legacy_context_when_no_authoritative_new_receipt_exists() {
    let temp = tempfile::tempdir().unwrap();
    init_git(temp.path());
    let mut project = crate::app::session::test_support::project_from(temp.path());
    let context = context();
    let state: crate::core::implementation::Implementation =
        serde_json::from_value(serde_json::json!({
            "ticket": "ticket-7",
            "task_uid": context.task_uid.clone(),
            "ticket_text": "synthetic task",
            "branch": "fix/synthetic",
            "base": "main",
            "base_commit": "0123456789abcdef0123456789abcdef01234567",
            "task_repository": temp.path().to_string_lossy().to_string(),
            "task_repository_kind": "clone",
            "status": "interrupted",
            "detail": "worker stopped before a fresh review receipt",
            "manager_repair_context": context.clone(),
        }))
        .unwrap();
    project
        .implementation_states
        .insert("ticket-7".into(), state);

    recover_previous_repairs(&mut project);

    assert_eq!(
        project.implementation_states["ticket-7"]
            .manager_repair_context
            .as_ref(),
        Some(&context)
    );
}

fn init_git(root: &Path) {
    let git = |args: &[&str]| {
        let output = Command::new("git")
            .args(args)
            .current_dir(root)
            .output()
            .expect("git is installed");
        assert!(output.status.success(), "git {args:?}");
    };
    git(&["init", "-q"]);
    git(&["config", "user.name", "Fixture User"]);
    git(&["config", "user.email", "fixture@example.invalid"]);
    std::fs::write(root.join("README.md"), "fixture\n").unwrap();
    git(&["add", "README.md"]);
    git(&["commit", "-qm", "fixture"]);
}
