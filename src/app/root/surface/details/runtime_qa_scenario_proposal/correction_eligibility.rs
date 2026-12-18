use crate::{
    app::session::Project,
    core::lifecycle::{GateActor, GateDecision, QaExecutionStateV1, TaskPhase, TaskRecord},
    runtime_qa::{QaExecutionTargetV1, QaPlatform, QaRunMode, QaRunRequestV1},
    ui::task_detail::RuntimeQaScenarioProposal,
};

pub(super) fn implementation_correction_available(
    project: &Project,
    ticket: &str,
    task: &TaskRecord,
    request: &QaRunRequestV1,
    execution: &QaExecutionStateV1,
    proposal: &RuntimeQaScenarioProposal,
) -> bool {
    let Some(implementation) = project.implementation_states.get(ticket) else {
        return false;
    };
    let Some(proposal_revision) = execution.dispatch_task_revision else {
        return false;
    };
    let Ok(root) = crate::runtime_qa::RuntimeQaStore::local_root_for_workspace(
        project.state.planning_store.project_id,
    ) else {
        return false;
    };
    let store = crate::runtime_qa::RuntimeQaStore::new(root);
    let Ok(approved) = store.load_approved_scenario_proposal(request, proposal_revision) else {
        return false;
    };
    if approved.task_revision != Some(proposal_revision)
        || approved.proposal_sha256.as_deref() != proposal.proposal_sha256.as_deref()
    {
        return false;
    }
    correction_eligible(
        task,
        request,
        execution,
        proposal,
        implementation,
        approved.execution_target,
    )
}

fn correction_eligible(
    task: &TaskRecord,
    request: &QaRunRequestV1,
    execution: &QaExecutionStateV1,
    proposal: &RuntimeQaScenarioProposal,
    implementation: &crate::core::implementation::Implementation,
    approved_target: QaExecutionTargetV1,
) -> bool {
    task.phase == TaskPhase::AwaitingRuntimeQa
        && task.review_history.len() >= 8
        && task.qa_correction_authorization.is_none()
        && execution.has_blocked_incomplete_report()
        && request.mode == QaRunMode::Production
        && request.relevant_platforms == [QaPlatform::LinuxDesktop]
        && request.workflow_subject.is_none()
        && proposal.incomplete_report_revision
        && !proposal.running
        && proposal.proposal_sha256.is_some()
        && approved_target == QaExecutionTargetV1::IsolatedContainer
        && implementation.status
            == crate::core::implementation::ImplementationStatus::AwaitingApproval
        && implementation.pr_url.is_none()
        && implementation.pr_state.is_none()
        && implementation.pr_details.is_none()
        && implementation.manager_repair_context.is_none()
        && implementation.task_repository_ready
        && implementation.task_uid.as_deref() == task.planning_item_uid.as_deref()
        && implementation.verified_head.as_deref() == task.reviewed_code_head_sha.as_deref()
        && implementation.verified_head.as_deref() == Some(request.code_head_sha.as_str())
        && task.code_review.as_ref().is_some_and(|review| {
            review.actor == GateActor::IndependentReviewer
                && review.decision == GateDecision::Approved
                && review.subject_uid == task.task_uid
                && review.subject_sha256 == task.implementation_sha256.clone().unwrap_or_default()
                && task
                    .review_history
                    .last()
                    .is_some_and(|last| last.receipt_uid == review.receipt_uid)
        })
}

#[cfg(test)]
mod tests {
    use super::correction_eligible;
    use crate::{
        core::lifecycle::{
            GateActor, GateDecision, GateReceipt, QaExecutionStateV1, QaExecutionStatusV1,
            TaskPhase, TaskRecord,
        },
        runtime_qa::{
            QaBoundedLimitsV1, QaExecutionTargetV1, QaPlatform, QaRunMode, QaRunRequestV1,
        },
        ui::task_detail::RuntimeQaScenarioProposal,
    };

    fn fixture() -> (
        TaskRecord,
        QaRunRequestV1,
        QaExecutionStateV1,
        RuntimeQaScenarioProposal,
        crate::core::implementation::Implementation,
    ) {
        let task_uid = "00000000-0000-4000-8000-000000000001";
        let planning_uid = "00000000-0000-4000-8000-000000000002";
        let feature_uid = "00000000-0000-4000-8000-000000000003";
        let hash = "a".repeat(64);
        let head = "b".repeat(40);
        let receipt = GateReceipt {
            receipt_uid: "00000000-0000-4000-8000-000000000004".into(),
            subject_uid: task_uid.into(),
            subject_sha256: hash.clone(),
            actor: GateActor::IndependentReviewer,
            decision: GateDecision::Approved,
            recorded_at_unix_ms: 100,
            evidence_refs: vec!["synthetic-review".into()],
            prompt_sha256: None,
            prompt_manifest: None,
            reviewer_run_id: Some("reviewer-run".into()),
            author_run_id: Some("author-run".into()),
            reviewer_session_id: Some("reviewer-session".into()),
            author_session_id: Some("author-session".into()),
        };
        let task = TaskRecord {
            schema_version: 1,
            task_uid: task_uid.into(),
            feature_uid: feature_uid.into(),
            planning_item_uid: Some(planning_uid.into()),
            task_spec_sha256: Some("c".repeat(64)),
            parent_task_uid: None,
            subtask_uids: Vec::new(),
            dependency_task_uids: Vec::new(),
            approved_requirement_ids: vec!["REQ-1".into()],
            phase: TaskPhase::AwaitingRuntimeQa,
            revision: 12,
            approved_plan_sha256: "d".repeat(64),
            implementation_sha256: Some(hash.clone()),
            reviewed_code_head_sha: Some(head.clone()),
            reviewed_code_subject_sha256: Some("e".repeat(64)),
            code_review: Some(receipt.clone()),
            review_history: vec![receipt; 8],
            repair_attempts: 8,
            consolidated_repair: None,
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
        let request = QaRunRequestV1 {
            schema_version: 1,
            mode: QaRunMode::Production,
            runtime_image_digest: None,
            runtime_image_profile: None,
            qa_run_id: "00000000-0000-4000-8000-000000000005".into(),
            parent_task_uid: task_uid.into(),
            target_id: Some("desktop-target".into()),
            planning_item_uid: Some(planning_uid.into()),
            feature_uid: feature_uid.into(),
            code_head_sha: head.clone(),
            build_artifact_sha256: "f".repeat(64),
            complete_diff_hash: hash.clone(),
            review_subject_sha256: "e".repeat(64),
            approved_spec_hash: task.approved_plan_sha256.clone(),
            requirement_ids: vec!["REQ-1".into()],
            acceptance_criteria: vec!["Shows the saved result".into()],
            relevant_platforms: vec![QaPlatform::LinuxDesktop],
            startup_recipe_ref: "recipe:desktop".into(),
            startup_recipe_sha256: "1".repeat(64),
            execution_session_id: "00000000-0000-4000-8000-000000000006".into(),
            driver_profile_version: "desktop-driver/v1".into(),
            test_data_fixture_ref: None,
            dependency_cache_refs: Vec::new(),
            bounded_limits: QaBoundedLimitsV1 {
                max_scenarios: 1,
                max_actions_per_scenario: 1,
                max_total_actions: 1,
                timeout_seconds: 10,
                max_evidence_bytes: 1024,
                max_screenshots: 1,
            },
            author_run_id: "author-run".into(),
            author_session_id: "author-session".into(),
            workflow_subject: None,
        };
        let execution = QaExecutionStateV1 {
            schema_version: 1,
            status: QaExecutionStatusV1::Blocked,
            request: Some(request.clone()),
            request_task_revision: Some(10),
            dispatch_task_revision: Some(10),
            scenario_feedback: None,
            scenario_observations: None,
            blocked_reason: Some("runtime QA outcome: Incomplete".into()),
            result_sha256: Some("2".repeat(64)),
            evidence_manifest_sha256: Some("3".repeat(64)),
            reviewer_execution_id: Some("review-run".into()),
            reviewer_session_id: Some("review-session".into()),
            applicability: None,
        };
        let proposal = RuntimeQaScenarioProposal {
            prepare_empty_desktop_fixture: false,
            qa_run_id: request.qa_run_id.clone(),
            headless_workflow: false,
            visual_decision_recorded: false,
            visual_review: None,
            task_revision: 12,
            proposal_sha256: Some("4".repeat(64)),
            scenarios: Vec::new(),
            supplemental_evidence: Vec::new(),
            operator_observations: None,
            approved: false,
            approved_execution_target: None,
            computer_qa_available: false,
            infrastructure_retry: false,
            incomplete_report_revision: true,
            qa_correction_available: false,
            synthesis_status: None,
            running: false,
            stale: true,
        };
        let implementation = serde_json::from_value(serde_json::json!({
            "ticket": "task.md",
            "task_uid": planning_uid,
            "ticket_text": "",
            "branch": "task/repair",
            "base": "main",
            "base_commit": head,
            "task_repository": "/tmp/assigned-task",
            "task_repository_kind": "clone",
            "task_repository_ready": true,
            "status": "awaiting_approval",
            "detail": "",
            "pr_url": null,
            "verified_head": head,
            "repository_id": "desktop-repo"
        }))
        .unwrap();
        (task, request, execution, proposal, implementation)
    }

    #[test]
    fn correction_eligibility_uses_the_actual_review_qa_and_implementation_records() {
        let (task, request, execution, proposal, implementation) = fixture();
        assert!(correction_eligible(
            &task,
            &request,
            &execution,
            &proposal,
            &implementation,
            QaExecutionTargetV1::IsolatedContainer,
        ));

        let mut fewer_reviews = task.clone();
        fewer_reviews.review_history.pop();
        assert!(!correction_eligible(
            &fewer_reviews,
            &request,
            &execution,
            &proposal,
            &implementation,
            QaExecutionTargetV1::IsolatedContainer,
        ));

        let mut stale_head = implementation.clone();
        stale_head.verified_head = Some("9".repeat(40));
        assert!(!correction_eligible(
            &task,
            &request,
            &execution,
            &proposal,
            &stale_head,
            QaExecutionTargetV1::IsolatedContainer,
        ));

        let mut publishing = implementation;
        publishing.pr_url = Some("https://example.invalid/pull/1".into());
        assert!(!correction_eligible(
            &task,
            &request,
            &execution,
            &proposal,
            &publishing,
            QaExecutionTargetV1::IsolatedContainer,
        ));
    }
}
