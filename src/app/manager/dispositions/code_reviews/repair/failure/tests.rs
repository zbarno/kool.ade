use super::*;

#[test]
fn failed_interrupted_batch_retains_attention_for_every_assigned_sibling() {
    use crate::core::{
        implementation::{ManagerCodeReviewRepairFindingV1, ManagerRepairContextV1},
        planning_work::{CodeReviewDispositionStatusV1, CodeReviewFindingDispositionV1, Work},
    };
    use std::process::Command;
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
    let mut project = crate::app::session::test_support::project_from(temp.path());
    let context = ManagerRepairContextV1 {
        work_id: "00000000-0000-4000-8000-000000000001".into(),
        task_uid: "00000000-0000-4000-8000-000000000002".into(),
        finding_id: "finding-a".into(),
        finding_fingerprint: Some("a".repeat(64)),
        reviewed_subject_hash: "b".repeat(64),
        reviewed_head_sha: "c".repeat(40),
        evidence_ref: "code-review-finding:0123456789abcdef01234567".into(),
        manager_reason: "This blocks the approved task behavior.".into(),
        finding_record: "First synthetic finding.".into(),
        reviewed_receipt_binding: Some("e".repeat(64)),
        code_review_findings: vec![ManagerCodeReviewRepairFindingV1 {
            work_id: "00000000-0000-4000-8000-000000000009".into(),
            finding_id: "finding-b".into(),
            finding_fingerprint: "d".repeat(64),
            evidence_ref: "code-review-finding:abcdef0123456789abcdef01".into(),
            manager_reason: "This also blocks the approved behavior.".into(),
            finding_record: "Second synthetic finding.".into(),
        }],
    };
    let mut state: crate::core::implementation::Implementation = serde_json::from_value(serde_json::json!({
        "ticket":"ticket-7", "task_uid":context.task_uid.clone(), "ticket_text":"synthetic",
        "branch":"fix/synthetic", "base":"main", "base_commit":"0123456789abcdef0123456789abcdef01234567",
        "task_repository":temp.path().to_string_lossy().to_string(), "task_repository_kind":"clone", "status":"interrupted",
        "detail":"interrupted", "manager_repair_context":context.clone()
    })).unwrap();
    state.status = crate::core::implementation::ImplementationStatus::Interrupted;
    project
        .implementation_states
        .insert("ticket-7".into(), state);
    for (position, (work_id, finding_id, fingerprint, evidence_ref)) in [
        (
            context.work_id.as_str(),
            "finding-a",
            "a".repeat(64),
            "code-review-finding:0123456789abcdef01234567",
        ),
        (
            context.code_review_findings[0].work_id.as_str(),
            "finding-b",
            "d".repeat(64),
            "code-review-finding:abcdef0123456789abcdef01",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let mut work = Work::new(
            String::new(),
            "Repair finding".into(),
            "Assigned repair".into(),
            "Synthetic".into(),
        );
        work.uid = work_id.into();
        work.kind = WorkKind::CodeReviewDisposition;
        work.status = if position == 1 {
            WorkStatus::Done
        } else {
            WorkStatus::InProgress
        };
        work.parent_uid = Some(context.task_uid.clone());
        work.code_review_disposition = Some(CodeReviewFindingDispositionV1 {
            finding_id: finding_id.into(),
            subject_hash: context.reviewed_subject_hash.clone(),
            scope: Some(crate::harness::prompt_catalog::FindingScopeV1::Blocking),
            finding_fingerprint: Some(fingerprint),
            occurrence_count: 1,
            arbitration_attempts: 0,
            status: CodeReviewDispositionStatusV1::AssignedRepair,
            decision_reason: "Assigned synthetic blocking finding.".into(),
            owner_work_id: work_id.into(),
            evidence_ref: evidence_ref.into(),
            receipt_binding: Some("e".repeat(64)),
        });
        project.planning_work.push(work);
    }
    mark_repair_failed(&mut project, "ticket-7", "synthetic interruption");
    for work_id in [
        context.work_id.as_str(),
        context.code_review_findings[0].work_id.as_str(),
    ] {
        let work = project
            .planning_work
            .iter()
            .find(|work| work.uid == work_id)
            .unwrap();
        assert_eq!(work.status, WorkStatus::NeedsAttention);
    }
    let retained = project.implementation_states["ticket-7"]
        .manager_repair_context
        .as_ref()
        .unwrap();
    assert_eq!(retained.code_review_findings.len(), 1);
    assert_eq!(
        retained.code_review_findings[0].work_id,
        "00000000-0000-4000-8000-000000000009"
    );
}
