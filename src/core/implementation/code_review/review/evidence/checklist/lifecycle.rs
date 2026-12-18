use crate::core::lifecycle::{
    ConsolidatedRepairAuthorizationV1, GateActor, GateDecision, TaskPhase, TaskRecord,
};

pub(super) fn repair_checklist_review_is_active(
    task: &TaskRecord,
    auth: &ConsolidatedRepairAuthorizationV1,
    state_task_uid: Option<&str>,
    diff_hash: &str,
) -> bool {
    task.planning_item_uid.as_deref() == state_task_uid
        && task.phase == TaskPhase::ReReview
        && task.implementation_sha256.as_deref() == Some(diff_hash)
        && diff_hash != auth.review_diff_sha256
        && !task.has_active_qa_correction()
        && task.review_history.last().is_some_and(|prior| {
            prior.actor == GateActor::IndependentReviewer
                && prior.decision == GateDecision::ChangesRequested
                && prior.subject_sha256 == auth.review_diff_sha256
                && prior.recorded_at_unix_ms < auth.direction_created_at_unix_ms
        })
}

pub(super) fn repair_checklist_lifecycle_matches(
    task: &TaskRecord,
    auth: &ConsolidatedRepairAuthorizationV1,
    state_task_uid: Option<&str>,
    diff_hash: &str,
) -> bool {
    let Some(planning_uid) = task.planning_item_uid.as_deref() else {
        return false;
    };
    state_task_uid == Some(planning_uid)
        && task.phase == TaskPhase::ReReview
        && auth.task_uid == task.task_uid
        && auth.approved_plan_sha256 == task.approved_plan_sha256
        && task.implementation_sha256.as_deref() == Some(diff_hash)
        && diff_hash != auth.review_diff_sha256
        && !task.has_active_qa_correction()
        && task.review_history.last().is_some_and(|prior| {
            prior.receipt_uid == auth.review_receipt_uid
                && prior.actor == GateActor::IndependentReviewer
                && prior.decision == GateDecision::ChangesRequested
                && prior.subject_sha256 == auth.review_diff_sha256
                && prior.recorded_at_unix_ms < auth.direction_created_at_unix_ms
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (TaskRecord, ConsolidatedRepairAuthorizationV1) {
        let old_diff = "a".repeat(64);
        let new_diff = "b".repeat(64);
        let auth = ConsolidatedRepairAuthorizationV1 {
            task_uid: "task-1".into(),
            approved_plan_sha256: "c".repeat(64),
            source_message_id: "message-1".into(),
            source_context_sha256: "d".repeat(64),
            direction_decision_uid: "decision-1".into(),
            direction_revision: 3,
            direction_created_at_unix_ms: 30,
            direction_sha256: "e".repeat(64),
            review_receipt_uid: "review-1".into(),
            review_subject_sha256: "f".repeat(64),
            review_diff_sha256: old_diff.clone(),
            reviewed_head_sha: "old-head".into(),
            blocking_finding_ids: vec!["finding-1".into()],
            authorized_at_revision: 4,
            consumed: true,
            prior_review_bindings: vec![],
            corrective_plan: None,
        };
        let task = TaskRecord {
            schema_version: 1,
            task_uid: "task-1".into(),
            feature_uid: "feature-1".into(),
            planning_item_uid: Some("planning-1".into()),
            task_spec_sha256: Some("1".repeat(64)),
            parent_task_uid: None,
            subtask_uids: vec![],
            dependency_task_uids: vec![],
            approved_requirement_ids: vec![],
            phase: TaskPhase::ReReview,
            revision: 5,
            approved_plan_sha256: auth.approved_plan_sha256.clone(),
            implementation_sha256: Some(new_diff),
            reviewed_code_head_sha: None,
            reviewed_code_subject_sha256: None,
            code_review: None,
            review_history: vec![crate::core::lifecycle::GateReceipt {
                receipt_uid: auth.review_receipt_uid.clone(),
                subject_uid: "task-1".into(),
                subject_sha256: old_diff,
                actor: GateActor::IndependentReviewer,
                decision: GateDecision::ChangesRequested,
                recorded_at_unix_ms: 20,
                evidence_refs: vec![],
                prompt_sha256: None,
                prompt_manifest: None,
                reviewer_run_id: None,
                author_run_id: None,
                reviewer_session_id: None,
                author_session_id: None,
            }],
            repair_attempts: 1,
            consolidated_repair: Some(auth.clone()),
            corrective_plan: None,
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
        (task, auth)
    }

    #[test]
    fn rereview_checklist_requires_the_bound_current_task_and_decision() {
        let (task, auth) = fixture();
        assert!(repair_checklist_lifecycle_matches(
            &task,
            &auth,
            Some("planning-1"),
            &"b".repeat(64),
        ));
        assert!(!repair_checklist_lifecycle_matches(
            &task,
            &auth,
            Some("stale-planning-uid"),
            &"b".repeat(64),
        ));
        let mut stale_decision = task.clone();
        stale_decision.review_history.last_mut().unwrap().decision = GateDecision::Approved;
        assert!(!repair_checklist_lifecycle_matches(
            &stale_decision,
            &auth,
            Some("planning-1"),
            &"b".repeat(64),
        ));
    }

    #[test]
    fn active_candidate_is_distinct_from_historical_authorization() {
        let (task, auth) = fixture();
        assert!(repair_checklist_review_is_active(
            &task,
            &auth,
            Some("planning-1"),
            &"b".repeat(64),
        ));
        let mut historical = task.clone();
        historical.review_history.last_mut().unwrap().subject_sha256 = "9".repeat(64);
        historical
            .review_history
            .last_mut()
            .unwrap()
            .recorded_at_unix_ms = 40;
        assert!(!repair_checklist_review_is_active(
            &historical,
            &auth,
            Some("planning-1"),
            &"b".repeat(64),
        ));
    }
}
