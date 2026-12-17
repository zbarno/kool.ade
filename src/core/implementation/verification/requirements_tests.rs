use super::*;

fn implementation(reviewed_head: &str, verified_head: &str) -> Implementation {
    let mut state: Implementation = serde_json::from_value(serde_json::json!({
        "ticket": "task.md",
        "task_uid": "00000000-0000-4000-8000-000000000002",
        "ticket_text": "Approved task",
        "branch": "fix/task",
        "base": "main",
        "base_commit": "base",
        "task_repository": "/tmp/task-clone",
        "task_repository_kind": "clone",
        "status": "changes_requested",
        "detail": "Manager assigned a scoped repair",
        "pr_url": null,
        "verified_head": verified_head
    }))
    .unwrap();
    state.manager_repair_context = Some(crate::core::implementation::ManagerRepairContextV1 {
        work_id: "00000000-0000-4000-8000-000000000001".into(),
        task_uid: "00000000-0000-4000-8000-000000000002".into(),
        finding_id: "finding-1".into(),
        finding_fingerprint: None,
        reviewed_subject_hash: "a".repeat(64),
        reviewed_head_sha: reviewed_head.into(),
        evidence_ref: "code-review-finding:0123456789abcdef01234567".into(),
        manager_reason: "Repair this blocking review finding.".into(),
        finding_record: "Blocking finding in src/lib.rs".into(),
        reviewed_receipt_binding: None,
        code_review_findings: Vec::new(),
    });
    state
}

#[test]
fn old_review_head_cannot_reuse_verification_but_new_repair_head_can() {
    let dir = tempfile::tempdir().unwrap();
    let old_head = "b".repeat(40);
    let new_head = "c".repeat(40);

    let old = implementation(&old_head, &old_head);
    assert!(!already_verified(dir.path(), &old, true, &old_head).unwrap());

    let repaired = implementation(&old_head, &new_head);
    assert!(already_verified(dir.path(), &repaired, true, &new_head).unwrap());
}
