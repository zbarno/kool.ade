use super::*;
use crate::core::lifecycle::TaskPhase;

#[path = "dependencies/integration.rs"]
mod integration;

/// Production boundary: the worker-context dependency gate must accept an
/// unmerged sibling only after the lifecycle record, exact task identities,
/// review, QA, specification receipt, and verified head all agree. The
/// integration path separately proves the real Git clone receives that head.
/// This unit test isolates authorization logic; no external dependency; setup
/// cost is negligible.
#[test]
fn only_done_reviewed_same_parent_dependency_can_be_used_before_merge() {
    let parent_uid = uuid::Uuid::new_v4().to_string();
    let parent_planning_uid = uuid::Uuid::new_v4().to_string();
    let feature_uid = uuid::Uuid::new_v4().to_string();
    let batch_uid = uuid::Uuid::new_v4().to_string();
    let current_uid = uuid::Uuid::new_v4().to_string();
    let dependency_uid = uuid::Uuid::new_v4().to_string();
    let current_lifecycle_uid = uuid::Uuid::new_v4().to_string();
    let dependency_lifecycle_uid = uuid::Uuid::new_v4().to_string();
    let current_metadata = task_metadata(
        &current_uid,
        &batch_uid,
        &parent_planning_uid,
        vec![dependency_uid.clone()],
    );
    let dependency_metadata = task_metadata(
        &dependency_uid,
        &batch_uid,
        &parent_planning_uid,
        Vec::new(),
    );
    let reviewed_head = "a".repeat(40);
    let current = lifecycle_record(
        &current_lifecycle_uid,
        &current_uid,
        &feature_uid,
        &parent_uid,
        TaskPhase::Ready,
        vec![dependency_lifecycle_uid.clone()],
    );
    let dependency = lifecycle_record(
        &dependency_lifecycle_uid,
        &dependency_uid,
        &feature_uid,
        &parent_uid,
        TaskPhase::Done,
        Vec::new(),
    );
    let mut parent = current.clone();
    parent.task_uid = parent_uid.clone();
    parent.planning_item_uid = Some(parent_planning_uid);
    parent.parent_task_uid = None;
    parent.subtask_uids = vec![current_lifecycle_uid, dependency_lifecycle_uid.clone()];
    let implementation: Implementation = serde_json::from_value(serde_json::json!({
        "ticket": "planning/tasks/feature/001-dependency.md",
        "task_uid": dependency_uid,
        "ticket_text": "# reviewed dependency",
        "branch": "koolade/dependency",
        "base": "main",
        "base_commit": "b".repeat(40),
        "task_repository": "fixtures/dependency-repo",
        "task_repository_kind": "clone",
        "status": "awaiting_approval",
        "detail": "",
        "pr_url": null,
        "verified_head": reviewed_head,
        "merged_commit": null,
        "pr_state": null
    }))
    .unwrap();
    assert!(super::super::super::task::reviewed_sibling_binding(
        &current,
        &dependency,
        &parent,
        &current_metadata,
        &dependency_metadata,
        &implementation,
    ));

    let mut foreign_parent = dependency.clone();
    foreign_parent.parent_task_uid = Some(uuid::Uuid::new_v4().to_string());
    assert!(!super::super::super::task::reviewed_sibling_binding(
        &current,
        &foreign_parent,
        &parent,
        &current_metadata,
        &dependency_metadata,
        &implementation,
    ));
    let mut unreviewed = dependency.clone();
    unreviewed.code_review = None;
    assert!(!super::super::super::task::reviewed_sibling_binding(
        &current,
        &unreviewed,
        &parent,
        &current_metadata,
        &dependency_metadata,
        &implementation,
    ));
    let mut qa_missing = dependency.clone();
    qa_missing.runtime_qa = None;
    assert!(!super::super::super::task::reviewed_sibling_binding(
        &current,
        &qa_missing,
        &parent,
        &current_metadata,
        &dependency_metadata,
        &implementation,
    ));
    let mut spec_missing = dependency.clone();
    spec_missing.spec_reconciliation = None;
    assert!(!super::super::super::task::reviewed_sibling_binding(
        &current,
        &spec_missing,
        &parent,
        &current_metadata,
        &dependency_metadata,
        &implementation,
    ));
    let mut stale_head = implementation.clone();
    stale_head.verified_head = Some("c".repeat(40));
    assert!(!super::super::super::task::reviewed_sibling_binding(
        &current,
        &dependency,
        &parent,
        &current_metadata,
        &dependency_metadata,
        &stale_head,
    ));
    let mut missing_reviewed_head = dependency.clone();
    missing_reviewed_head.reviewed_code_head_sha = None;
    assert!(!super::super::super::task::reviewed_sibling_binding(
        &current,
        &missing_reviewed_head,
        &parent,
        &current_metadata,
        &dependency_metadata,
        &implementation,
    ));
    let mut missing_implementation_head = implementation.clone();
    missing_implementation_head.verified_head = None;
    assert!(!super::super::super::task::reviewed_sibling_binding(
        &current,
        &dependency,
        &parent,
        &current_metadata,
        &dependency_metadata,
        &missing_implementation_head,
    ));
    let mut ordinary = current.clone();
    ordinary.parent_task_uid = None;
    assert!(!super::super::super::task::reviewed_sibling_binding(
        &ordinary,
        &dependency,
        &parent,
        &current_metadata,
        &dependency_metadata,
        &implementation,
    ));
    let mut parent_without_dependency = parent.clone();
    parent_without_dependency
        .subtask_uids
        .retain(|uid| uid != &dependency_lifecycle_uid);
    assert!(!super::super::super::task::reviewed_sibling_binding(
        &current,
        &dependency,
        &parent_without_dependency,
        &current_metadata,
        &dependency_metadata,
        &implementation,
    ));
}

fn task_metadata(
    uid: &str,
    batch_uid: &str,
    parent_uid: &str,
    dependency_uids: Vec<String>,
) -> crate::artifacts::task_docs::TaskMetadata {
    let identity = crate::domain::ArtifactIdentity {
        uid: uid.into(),
        display_id: uid[..8].into(),
        title: "Fixture task".into(),
        parent_uid: Some(batch_uid.into()),
    };
    crate::artifacts::task_docs::TaskMetadata::new(&identity, "repo", dependency_uids)
        .unwrap()
        .with_parent_task_uid(Some(parent_uid))
        .unwrap()
}

fn lifecycle_record(
    lifecycle_uid: &str,
    uid: &str,
    feature_uid: &str,
    parent_uid: &str,
    phase: TaskPhase,
    dependencies: Vec<String>,
) -> crate::core::lifecycle::TaskRecord {
    let approved = serde_json::json!({
        "receipt_uid": uuid::Uuid::new_v4(),
        "subject_uid": uid,
        "subject_sha256": "d".repeat(64),
        "actor": "independent_reviewer",
        "decision": "approved",
        "recorded_at_unix_ms": 1,
        "evidence_refs": [],
        "reviewer_run_id": null,
        "author_run_id": null,
        "reviewer_session_id": null,
        "author_session_id": null
    });
    serde_json::from_value(serde_json::json!({
        "schema_version": 1,
        "task_uid": lifecycle_uid,
        "feature_uid": feature_uid,
        "planning_item_uid": uid,
        "parent_task_uid": parent_uid,
        "subtask_uids": [],
        "dependency_task_uids": dependencies,
        "approved_requirement_ids": [],
        "phase": phase,
        "revision": 1,
        "approved_plan_sha256": "e".repeat(64),
        "implementation_sha256": "f".repeat(64),
        "reviewed_code_head_sha": "a".repeat(40),
        "reviewed_code_subject_sha256": "b".repeat(64),
        "code_review": approved,
        "review_history": [],
        "repair_attempts": 0,
        "runtime_qa": approved,
        "qa_execution": null,
        "spec_reconciliation": approved,
        "spec_reconciliation_blocker": null,
        "spec_reconciliation_proposal_sha256": null,
        "spec_reconciliation_spec_sha256": null,
        "spec_reconciliation_proposal_json": null,
        "pr_work_item_uid": null
    }))
    .unwrap()
}
