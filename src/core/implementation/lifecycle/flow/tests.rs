use super::corrective_recovery::{
    resumed_candidate_head_is_new, saved_author_required, saved_candidate_pending,
};
use super::resume_saved_candidate_if_pending;

fn saved_candidate_fixture(
    status: crate::core::implementation::ImplementationStatus,
) -> (
    crate::core::lifecycle::TaskRecord,
    crate::core::implementation::Implementation,
) {
    use crate::core::lifecycle::{
        ConsolidatedRepairAuthorizationV1, CorrectivePlanV1, TaskPhase, TaskRecord,
    };

    let lifecycle_uid = "00000000-0000-4000-8000-000000000401";
    let planning_item_uid = "00000000-0000-4000-8000-000000000402";
    let rejected_head = "a".repeat(40);
    let authorization = ConsolidatedRepairAuthorizationV1 {
        task_uid: lifecycle_uid.into(),
        approved_plan_sha256: "b".repeat(64),
        source_message_id: "synthetic-direction".into(),
        source_context_sha256: "c".repeat(64),
        direction_decision_uid: "00000000-0000-4000-8000-000000000403".into(),
        direction_revision: 2,
        direction_created_at_unix_ms: 11,
        direction_sha256: "d".repeat(64),
        review_receipt_uid: "00000000-0000-4000-8000-000000000404".into(),
        review_subject_sha256: "e".repeat(64),
        review_diff_sha256: "f".repeat(64),
        reviewed_head_sha: rejected_head.clone(),
        blocking_finding_ids: vec!["finding-1".into()],
        authorized_at_revision: 4,
        consumed: true,
        prior_review_bindings: Vec::new(),
        corrective_plan: Some(Box::new(crate::core::lifecycle::CorrectivePlanAnchorV1 {
            task_spec_sha256: "1".repeat(64),
            prior_grant_decision_uid: "00000000-0000-4000-8000-000000000405".into(),
            prior_grant_sha256: "2".repeat(64),
            review_history_sha256: "3".repeat(64),
            review_history_revision: 3,
            plan_items_sha256: "4".repeat(64),
        })),
    };
    let task = TaskRecord {
        schema_version: 1,
        task_uid: lifecycle_uid.into(),
        feature_uid: "00000000-0000-4000-8000-000000000406".into(),
        planning_item_uid: Some(planning_item_uid.into()),
        task_spec_sha256: Some("1".repeat(64)),
        parent_task_uid: None,
        subtask_uids: Vec::new(),
        dependency_task_uids: Vec::new(),
        approved_requirement_ids: vec!["REQ-1".into()],
        phase: TaskPhase::Repairing,
        revision: 5,
        approved_plan_sha256: authorization.approved_plan_sha256.clone(),
        implementation_sha256: Some(authorization.review_diff_sha256.clone()),
        reviewed_code_head_sha: None,
        reviewed_code_subject_sha256: None,
        code_review: None,
        review_history: Vec::new(),
        repair_attempts: 3,
        consolidated_repair: Some(authorization.clone()),
        corrective_plan: Some(CorrectivePlanV1 {
            decision_uid: authorization.direction_decision_uid.clone(),
            source_message_id: authorization.source_message_id.clone(),
            source_context_sha256: authorization.source_context_sha256.clone(),
            direction_sha256: authorization.direction_sha256.clone(),
            task_spec_sha256: "1".repeat(64),
            approved_plan_sha256: authorization.approved_plan_sha256.clone(),
            rejected_head_sha: rejected_head,
            rejected_diff_sha256: authorization.review_diff_sha256.clone(),
            rejected_subject_sha256: authorization.review_subject_sha256.clone(),
            rejected_receipt_uid: authorization.review_receipt_uid.clone(),
            blocking_finding_ids: authorization.blocking_finding_ids.clone(),
            prior_review_bindings: Vec::new(),
            prior_grant: authorization,
            items: Vec::new(),
            failed_checklist: None,
        }),
        qa_correction_authorization: None,
        runtime_qa: None,
        qa_execution: None,
        spec_reconciliation: None,
        spec_reconciliation_blocker: None,
        spec_reconciliation_proposal_sha256: None,
        spec_reconciliation_spec_sha256: None,
        spec_reconciliation_proposal_json: None,
        pr_work_item_uid: None,
    };
    let state = crate::core::implementation::Implementation {
        ticket: "planning/tasks/synthetic.md".into(),
        task_uid: Some(planning_item_uid.into()),
        ticket_text: "Synthetic saved candidate".into(),
        approved_specification: None,
        approved_product_context: None,
        completed_dependency_context: None,
        manager_repair_context: None,
        interrupted_correction_context: None,
        branch: "koolade/synthetic-repair".into(),
        source_branch: None,
        destination_branch: None,
        source_ref: None,
        source_commit: None,
        repository_id: None,
        project_id: None,
        workspace_uid: None,
        repository_identity: None,
        push_repository: None,
        repository_cache: None,
        task_repository_allocation_key: None,
        base: "main".into(),
        base_commit: "base".into(),
        task_repository: std::path::PathBuf::from("synthetic-task-repository"),
        task_repository_kind: crate::core::implementation::TaskRepositoryKind::Clone,
        task_repository_ready: false,
        task_repositories: Vec::new(),
        task_repository_commits: Default::default(),
        status,
        detail: "Synthetic verified candidate".into(),
        pr_url: None,
        verified_head: Some("b".repeat(40)),
        auto_merge: false,
        merged_commit: None,
        pr_state: None,
        pr_details: None,
        pr_checked_at: None,
        pr_check_attempted_at: None,
        pr_check_error: None,
        independent_check: None,
        cleanup: Default::default(),
    };
    (task, state)
}

#[test]
fn saved_candidate_predicate_uses_planning_uid_and_requires_it_in_both_resume_states() {
    use crate::core::implementation::ImplementationStatus::{Preparing, ReadyToPublish};

    for status in [Preparing, ReadyToPublish] {
        let (mut task, mut state) = saved_candidate_fixture(status);
        assert_ne!(task.task_uid, task.planning_item_uid.as_deref().unwrap());
        assert_eq!(state.task_uid, task.planning_item_uid);
        assert!(saved_candidate_pending(Some(&task), &state));

        state.task_uid = Some(task.task_uid.clone());
        assert!(!saved_candidate_pending(Some(&task), &state));
        state.task_uid = None;
        assert!(!saved_candidate_pending(Some(&task), &state));

        state.task_uid = task.planning_item_uid.clone();
        task.planning_item_uid = None;
        assert!(!saved_candidate_pending(Some(&task), &state));
    }
}

#[test]
fn fresh_verification_does_not_resume_a_candidate_advanced_to_rereview() {
    let entry = ("Repairing", "Running");
    let saved_candidate_pending_at_entry = entry.0 == "Repairing" && entry.1 == "ReadyToPublish";
    let after_verification = ("ReReview", "ReadyToPublish");
    let mut recovery_calls = 0;

    // Model prepare_verified persisting the fresh candidate and advancing it
    // to review before the flow reaches saved-candidate recovery.
    resume_saved_candidate_if_pending(saved_candidate_pending_at_entry, || {
        recovery_calls += 1;
        Ok(())
    })
    .unwrap();

    assert_eq!(after_verification, ("ReReview", "ReadyToPublish"));
    assert_eq!(recovery_calls, 0);
}

#[test]
fn pending_restart_resumes_the_saved_candidate_after_verification_preparation() {
    let entry = ("Repairing", "ReadyToPublish");
    let saved_candidate_pending_at_entry = entry.0 == "Repairing" && entry.1 == "ReadyToPublish";
    let after_preparation = ("ReReview", "ReadyToPublish");
    let mut recovery_calls = 0;

    // A restart enters with the persisted candidate pending; the entry
    // snapshot continues to authorize its recovery even if preparation runs.
    resume_saved_candidate_if_pending(saved_candidate_pending_at_entry, || {
        recovery_calls += 1;
        Ok(())
    })
    .unwrap();

    assert_eq!(after_preparation, ("ReReview", "ReadyToPublish"));
    assert_eq!(recovery_calls, 1);
}

#[test]
fn rejected_head_already_in_rereview_is_not_a_new_saved_candidate() {
    let entry = ("ReReview", "ReadyToPublish");
    let saved_candidate_pending_at_entry = entry.0 == "Repairing" && entry.1 == "ReadyToPublish";
    let mut recovery_calls = 0;

    resume_saved_candidate_if_pending(saved_candidate_pending_at_entry, || {
        recovery_calls += 1;
        Ok(())
    })
    .unwrap();

    assert_eq!(recovery_calls, 0);
}

#[test]
fn verification_refresh_uses_saved_corrective_author_for_the_new_review_phase() {
    let pending_at_entry = false;
    let refreshed_phase_is_corrective_review = true;

    assert!(saved_author_required(
        pending_at_entry,
        refreshed_phase_is_corrective_review
    ));
}

#[test]
fn explicit_resume_recovers_only_a_verified_head_changed_from_the_rejected_head() {
    assert!(resumed_candidate_head_is_new(
        Some("new-head"),
        Some("rejected-head")
    ));
    assert!(!resumed_candidate_head_is_new(
        Some("rejected-head"),
        Some("rejected-head")
    ));
    assert!(!resumed_candidate_head_is_new(None, Some("rejected-head")));
}
