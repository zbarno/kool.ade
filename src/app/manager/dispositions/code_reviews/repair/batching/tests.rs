use super::*;
use crate::{
    app::manager::catalog::code_reviews::{FindingTarget, receipt_binding},
    core::planning_work::{CodeReviewDispositionStatusV1, CodeReviewFindingDispositionV1, Work},
    harness::prompt_catalog::{
        EvidenceConfidentiality, EvidenceItem, EvidenceOrigin, FindingKind, FindingScopeV1,
        ReviewFindingV1, Severity,
    },
};
use std::process::Command;

fn finding(id: &str, requirement: &str) -> ReviewFindingV1 {
    ReviewFindingV1 {
        id: id.into(),
        requirement: requirement.into(),
        location_detail: None,
        rationale: format!("Missing {requirement}"),
        affected_requirement_ids: vec![requirement.into()],
        suggested_action: None,
        severity: Severity::High,
        kind: FindingKind::Correctness,
        scope: Some(FindingScopeV1::Blocking),
        location: "src/lib.rs:1".into(),
        evidence: vec![format!("evidence-{id}")],
        repro: None,
        proposed_correction: format!("Implement {requirement}"),
    }
}

fn work(uid: &str, finding: &ReviewFindingV1, evidence_id: &str, binding: &str) -> Work {
    let mut work = Work::new(
        String::new(),
        "Review repair".into(),
        "Assigned".into(),
        "Synthetic".into(),
    );
    work.uid = uid.into();
    work.kind = WorkKind::CodeReviewDisposition;
    work.status = WorkStatus::Todo;
    work.parent_uid = Some("00000000-0000-4000-8000-000000000005".into());
    work.code_review_disposition = Some(CodeReviewFindingDispositionV1 {
        finding_id: finding.id.clone(),
        subject_hash: "a".repeat(64),
        scope: Some(FindingScopeV1::Blocking),
        finding_fingerprint: Some(implementation::finding_fingerprint(finding)),
        occurrence_count: 1,
        arbitration_attempts: 0,
        status: CodeReviewDispositionStatusV1::AssignedRepair,
        decision_reason: "This finding blocks the approved task behavior.".into(),
        owner_work_id: uid.into(),
        evidence_ref: evidence_id.into(),
        receipt_binding: Some(binding.into()),
    });
    work
}

#[test]
fn historical_done_assignment_does_not_hide_the_current_repair_subject() {
    let finding = finding("finding-a", "REQ-A");
    let mut historical = work(
        "00000000-0000-4000-8000-000000000001",
        &finding,
        "code-review-finding:0123456789abcdef01234567",
        &"f".repeat(64),
    );
    historical.status = WorkStatus::Done;
    let head = "c".repeat(40);
    let historical_subject = "e".repeat(64);
    let current_subject = "a".repeat(64);
    assert!(!is_current_assignment_candidate(
        &historical,
        crate::core::lifecycle::TaskPhase::Repairing,
        Some(head.as_str()),
        Some(historical_subject.as_str()),
        Some(head.as_str()),
    ));
    assert!(is_current_assignment_candidate(
        &historical,
        crate::core::lifecycle::TaskPhase::Repairing,
        Some(head.as_str()),
        Some(current_subject.as_str()),
        Some(head.as_str()),
    ));
    historical.status = WorkStatus::NeedsAttention;
    assert!(is_current_assignment_candidate(
        &historical,
        crate::core::lifecycle::TaskPhase::Repairing,
        Some(head.as_str()),
        Some(current_subject.as_str()),
        Some(head.as_str()),
    ));
}

#[test]
fn repeated_attention_mark_does_not_append_the_same_blocker_again() {
    let (_temp, mut project) = setup_project();
    let finding = finding("finding-a", "REQ-A");
    project.planning_work = vec![work(
        "00000000-0000-4000-8000-000000000001",
        &finding,
        "code-review-finding:0123456789abcdef01234567",
        &"a".repeat(64),
    )];

    mark_dispatch_attention(&mut project, 0, "authorization was revoked");
    let detail = project.planning_work[0].detail.clone();
    mark_dispatch_attention(&mut project, 0, "authorization was revoked");

    assert_eq!(project.planning_work[0].status, WorkStatus::NeedsAttention);
    assert_eq!(project.planning_work[0].detail, detail);
}

fn setup_project() -> (tempfile::TempDir, Project) {
    let temp = tempfile::tempdir().unwrap();
    let git = |args: &[&str]| {
        let output = Command::new("git")
            .args(args)
            .current_dir(temp.path())
            .output()
            .unwrap();
        assert!(output.status.success());
    };
    git(&["init", "-q"]);
    git(&["config", "user.name", "Fixture User"]);
    git(&["config", "user.email", "fixture@example.invalid"]);
    std::fs::write(temp.path().join("README.md"), "synthetic\n").unwrap();
    git(&["add", "README.md"]);
    git(&["commit", "-qm", "fixture"]);
    let project = crate::app::session::test_support::project_from(temp.path());
    (temp, project)
}

#[test]
fn batch_lookup_rejects_missing_stale_and_duplicate_siblings_without_partial_assignment() {
    let (_temp, mut project) = setup_project();
    let first = finding("finding-a", "REQ-A");
    let second = finding("finding-b", "REQ-B");
    let summary = implementation::ManagerCodeReviewFindings {
        task_uid: "00000000-0000-4000-8000-000000000005".into(),
        subject_hash: "a".repeat(64),
        diff_hash: "b".repeat(64),
        head_sha: "c".repeat(40),
        prompt_hash: "d".repeat(64),
        reviewer_run_id: "review-run".into(),
        reviewer_session_id: "review-session".into(),
        author_run_id: "author-run".into(),
        author_session_id: "author-session".into(),
        pass: false,
        outcome: None,
        coverage: Vec::new(),
        untested: Vec::new(),
        examined_files: Vec::new(),
        tested_evidence_ids: Vec::new(),
        unexamined_areas: Vec::new(),
        findings: vec![first.clone(), second.clone()],
    };
    let binding = receipt_binding(&summary);
    let first_id = "code-review-finding:0123456789abcdef01234567";
    let second_id = "code-review-finding:abcdef0123456789abcdef01";
    let mut primary = work(
        "00000000-0000-4000-8000-000000000001",
        &first,
        first_id,
        &binding,
    );
    let sibling = work(
        "00000000-0000-4000-8000-000000000009",
        &second,
        second_id,
        &binding,
    );
    primary.parent_uid = sibling.parent_uid.clone();
    project.planning_work = vec![primary, sibling];
    let evidence = |id: &str| EvidenceItem {
        id: id.into(),
        workspace_uid: project
            .state
            .planning_store
            .project_id
            .hyphenated()
            .to_string(),
        origin: EvidenceOrigin::Application,
        confidentiality: EvidenceConfidentiality::WorkspacePrivate,
        source: "validated current-head review finding".into(),
        content: "synthetic finding evidence".into(),
    };
    let target = |finding: &ReviewFindingV1, binding: String| FindingTarget {
        task_uid: "00000000-0000-4000-8000-000000000005".into(),
        feature_uid: "00000000-0000-4000-8000-000000000006".into(),
        subject_hash: "a".repeat(64),
        finding_id: finding.id.clone(),
        finding_fingerprint: implementation::finding_fingerprint(finding),
        scope: FindingScopeV1::Blocking,
        receipt_binding: binding,
    };
    let current = vec![
        (evidence(first_id), target(&first, binding.clone())),
        (evidence(second_id), target(&second, binding.clone())),
    ];
    let args = |project: &Project, current: &[(EvidenceItem, FindingTarget)]| {
        compatible_siblings(
            project,
            0,
            "00000000-0000-4000-8000-000000000005",
            &"a".repeat(64),
            &summary,
            false,
            current,
        )
    };
    assert_eq!(args(&project, &current).unwrap().0.len(), 1);

    let mut historical = work(
        "00000000-0000-4000-8000-000000000010",
        &first,
        first_id,
        &"e".repeat(64),
    );
    historical.status = WorkStatus::Done;
    historical
        .code_review_disposition
        .as_mut()
        .unwrap()
        .subject_hash = "f".repeat(64);
    project.planning_work.push(historical);
    let mut historical_attention = work(
        "00000000-0000-4000-8000-000000000011",
        &first,
        first_id,
        &"e".repeat(64),
    );
    historical_attention.status = WorkStatus::NeedsAttention;
    historical_attention
        .code_review_disposition
        .as_mut()
        .unwrap()
        .subject_hash = "f".repeat(64);
    project.planning_work.push(historical_attention);
    assert_eq!(args(&project, &current).unwrap().0.len(), 1);

    let sibling = project.planning_work.remove(1);
    assert!(args(&project, &current).is_err());
    project.planning_work.insert(1, sibling);

    project.planning_work[1]
        .code_review_disposition
        .as_mut()
        .unwrap()
        .status = CodeReviewDispositionStatusV1::PromotedFollowUp;
    assert!(args(&project, &current).unwrap().0.is_empty());
    project.planning_work[1]
        .code_review_disposition
        .as_mut()
        .unwrap()
        .status = CodeReviewDispositionStatusV1::Contested;
    assert!(args(&project, &current).unwrap().0.is_empty());
    project.planning_work[1]
        .code_review_disposition
        .as_mut()
        .unwrap()
        .status = CodeReviewDispositionStatusV1::AssignedRepair;
    project.planning_work[1].status = WorkStatus::NeedsAttention;
    assert!(args(&project, &current).is_err());
    assert!(
        compatible_siblings(
            &project,
            0,
            "00000000-0000-4000-8000-000000000005",
            &"a".repeat(64),
            &summary,
            true,
            &current,
        )
        .is_ok()
    );
    project.planning_work[1].status = WorkStatus::Todo;
    project.planning_work[1]
        .code_review_disposition
        .as_mut()
        .unwrap()
        .receipt_binding = Some("e".repeat(64));
    assert!(args(&project, &current).is_err());
    project.planning_work[1]
        .code_review_disposition
        .as_mut()
        .unwrap()
        .receipt_binding = Some(binding.clone());

    project.planning_work[0]
        .code_review_disposition
        .as_mut()
        .unwrap()
        .receipt_binding = None;
    assert_eq!(args(&project, &current).unwrap().0.len(), 1);
    project.planning_work[0]
        .code_review_disposition
        .as_mut()
        .unwrap()
        .receipt_binding = Some(binding.clone());
    project.planning_work[1]
        .code_review_disposition
        .as_mut()
        .unwrap()
        .receipt_binding = None;
    assert_eq!(args(&project, &current).unwrap().0.len(), 1);
    project.planning_work[1]
        .code_review_disposition
        .as_mut()
        .unwrap()
        .receipt_binding = Some(binding.clone());
    assert!(args(&project, &current[..1]).is_err());
    let mut stale = current.clone();
    stale[1].1.receipt_binding = "e".repeat(64);
    assert!(args(&project, &stale).is_err());
    project.planning_work[1]
        .code_review_disposition
        .as_mut()
        .unwrap()
        .finding_id = "finding-a".into();
    assert!(
        compatible_siblings(
            &project,
            0,
            "00000000-0000-4000-8000-000000000005",
            &"a".repeat(64),
            &summary,
            false,
            &current
        )
        .is_err()
    );
    let mut duplicate_summary = summary.clone();
    duplicate_summary.findings.push(first);
    assert!(
        compatible_siblings(
            &project,
            0,
            "00000000-0000-4000-8000-000000000005",
            &"a".repeat(64),
            &duplicate_summary,
            false,
            &current
        )
        .is_err()
    );
}
