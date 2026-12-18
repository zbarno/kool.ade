fn rendered_binding_matches_task(
    task: &crate::core::lifecycle::TaskRecord,
    document_uid: &str,
    binding: &crate::ui::task_detail::ConsolidatedRepairApprovalBinding,
) -> bool {
    task.planning_item_uid.as_deref() == Some(document_uid)
        && task.task_uid == binding.task_uid
        && task.revision == binding.task_revision
        && task.reviewed_code_subject_sha256.as_deref()
            == Some(binding.review_subject_sha256.as_str())
        && task.code_review.as_ref().is_some_and(|receipt| {
            receipt.receipt_uid == binding.review_receipt_uid
                && receipt.actor == crate::core::lifecycle::GateActor::IndependentReviewer
                && receipt.decision == crate::core::lifecycle::GateDecision::ChangesRequested
        })
}

pub(crate) fn current_blocking_scope(
    project: &crate::app::session::Project,
    task: &crate::core::lifecycle::TaskRecord,
) -> anyhow::Result<(
    crate::core::implementation::ManagerCodeReviewFindings,
    crate::core::lifecycle::GateReceipt,
    Vec<String>,
)> {
    let planning_item_uid = task.planning_item_uid.as_deref().ok_or_else(|| {
        anyhow::anyhow!("The lifecycle task has no current planning item identity.")
    })?;
    let Some(implementation_state) = project
        .implementation_states
        .values()
        .find(|state| state.task_uid.as_deref() == Some(planning_item_uid))
    else {
        anyhow::bail!("The implementation record for this planning item is missing.");
    };
    let Some(summary) = crate::core::implementation::manager_findings_for_task(
        &project.state.planning_store.root,
        &implementation_state.ticket,
        planning_item_uid,
    )?
    else {
        anyhow::bail!(
            "Cannot authorize a consolidated repair without the latest validated review findings."
        );
    };
    let review = task
        .code_review
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("The current independent review receipt is missing."))?;
    let blocking_ids = crate::app::manager::current_blocking_review_finding_ids(
        project,
        &implementation_state.ticket,
        planning_item_uid,
        &summary,
    )
    .map_err(anyhow::Error::msg)?;
    anyhow::ensure!(
        !summary.pass
            && summary.task_uid == planning_item_uid
            && task.implementation_sha256.as_deref() == Some(summary.diff_hash.as_str())
            && task.reviewed_code_subject_sha256.as_deref() == Some(summary.subject_hash.as_str())
            && task.reviewed_code_head_sha.as_deref() == Some(summary.head_sha.as_str())
            && review.subject_sha256 == summary.diff_hash
            && review.subject_uid == task.task_uid
            && review.actor == crate::core::lifecycle::GateActor::IndependentReviewer
            && review.decision == crate::core::lifecycle::GateDecision::ChangesRequested
            && review.reviewer_run_id.as_deref() == Some(summary.reviewer_run_id.as_str())
            && review.reviewer_session_id.as_deref() == Some(summary.reviewer_session_id.as_str())
            && review.author_run_id.as_deref() == Some(summary.author_run_id.as_str())
            && review.author_session_id.as_deref() == Some(summary.author_session_id.as_str())
            && task
                .review_history
                .last()
                .is_some_and(|last| last.receipt_uid == review.receipt_uid)
            && !blocking_ids.is_empty(),
        "The latest task review is stale or no longer has validated Manager blockers."
    );
    Ok((summary, review.clone(), blocking_ids))
}

pub(super) fn preflight(
    project: &crate::app::session::Project,
    task: &crate::core::lifecycle::TaskRecord,
    document_uid: &str,
    binding: &crate::ui::task_detail::ConsolidatedRepairApprovalBinding,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        rendered_binding_matches_task(task, document_uid, binding)
            && task.phase == crate::core::lifecycle::TaskPhase::Repairing
            && task.repair_budget_exhausted()
            && task.can_receive_consolidated_repair_approval(),
        "This task or repair review changed after the approval control was rendered. Refresh Task Details before approving."
    );
    let (_, review, _) = current_blocking_scope(project, task)?;
    anyhow::ensure!(
        review.receipt_uid == binding.review_receipt_uid
            && task.reviewed_code_subject_sha256.as_deref()
                == Some(binding.review_subject_sha256.as_str()),
        "The review receipt or subject changed after the approval control was rendered. Refresh Task Details before approving."
    );
    Ok(())
}

pub(super) fn authorize(
    project: &crate::app::session::Project,
    task: &crate::core::lifecycle::TaskRecord,
    task_intent_uid: &str,
    decision: &crate::core::planning_work::TaskDecisionRecordV1,
    binding: &crate::ui::task_detail::ConsolidatedRepairApprovalBinding,
) -> anyhow::Result<()> {
    preflight(
        project,
        task,
        task.planning_item_uid.as_deref().unwrap_or_default(),
        binding,
    )?;
    anyhow::ensure!(
        decision.affected_requirement_ids == task.approved_requirement_ids
            && decision.task_spec_sha256 == task.task_spec_sha256.clone().unwrap_or_default()
            && decision.approved_plan_sha256 == task.approved_plan_sha256,
        "The saved direction does not bind to the task's approved requirements and plan."
    );
    let durable = crate::core::planning_work::load(&project.state.planning_store)?
        .into_iter()
        .find(|owner| owner.uid == task_intent_uid)
        .and_then(|owner| {
            owner.task_decisions.into_iter().find(|saved| {
                saved.decision_uid == decision.decision_uid
                    && saved.task_uid == task.task_uid
                    && saved.approved_plan_sha256 == task.approved_plan_sha256
                    && saved.source_context_sha256 == decision.source_context_sha256
                    && saved.source_message_id == decision.source_message_id
                    && saved.affected_requirement_ids == task.approved_requirement_ids
                    && saved.status == crate::core::planning_work::TaskDecisionStatusV1::Active
            })
        })
        .ok_or_else(|| {
            anyhow::anyhow!("The repair direction is not a current durable user decision.")
        })?;
    let (summary, review, blocking_finding_ids) = current_blocking_scope(project, task)?;
    anyhow::ensure!(
        durable.created_at_unix_ms > review.recorded_at_unix_ms,
        "The task direction must be recorded after the current independent review."
    );
    let prior_review_bindings = task
        .consolidated_repair
        .as_ref()
        .map_or_else(Vec::new, |prior| {
            let mut bindings = prior.prior_review_bindings.clone();
            bindings.push(crate::core::lifecycle::ConsolidatedRepairReviewBindingV1 {
                review_receipt_uid: prior.review_receipt_uid.clone(),
                review_subject_sha256: prior.review_subject_sha256.clone(),
                review_diff_sha256: prior.review_diff_sha256.clone(),
                reviewed_head_sha: prior.reviewed_head_sha.clone(),
            });
            bindings
        });
    let authorization = crate::core::lifecycle::ConsolidatedRepairAuthorizationV1 {
        task_uid: task.task_uid.clone(),
        approved_plan_sha256: task.approved_plan_sha256.clone(),
        source_message_id: durable.source_message_id,
        source_context_sha256: durable.source_context_sha256,
        direction_decision_uid: durable.decision_uid,
        direction_revision: durable.created_revision,
        direction_created_at_unix_ms: durable.created_at_unix_ms,
        direction_sha256: durable.authorization_receipt.subject_sha256,
        review_receipt_uid: review.receipt_uid,
        review_subject_sha256: summary.subject_hash,
        review_diff_sha256: summary.diff_hash,
        reviewed_head_sha: summary.head_sha,
        blocking_finding_ids,
        authorized_at_revision: task.revision,
        consumed: false,
        prior_review_bindings,
        corrective_plan: None,
    };
    crate::core::lifecycle::LifecycleStore::new(&project.state.planning_store).apply_task_event(
        &task.task_uid,
        task.revision,
        &uuid::Uuid::new_v4().hyphenated().to_string(),
        crate::core::lifecycle::TaskEvent::ConsolidatedRepairAuthorized { authorization },
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::rendered_binding_matches_task;
    use crate::{
        core::lifecycle::{GateActor, GateDecision, GateReceipt, TaskPhase, TaskRecord},
        ui::task_detail::ConsolidatedRepairApprovalBinding,
    };

    #[test]
    fn rendered_approval_binding_keeps_lifecycle_and_planning_ids_and_hashes_distinct() {
        let lifecycle_uid = "00000000-0000-4000-8000-000000000101";
        let planning_uid = "00000000-0000-4000-8000-000000000102";
        let receipt_uid = "00000000-0000-4000-8000-000000000103";
        let diff_hash = "a".repeat(64);
        let review_subject_hash = "b".repeat(64);
        let task = TaskRecord {
            schema_version: 1,
            task_uid: lifecycle_uid.into(),
            feature_uid: "00000000-0000-4000-8000-000000000104".into(),
            planning_item_uid: Some(planning_uid.into()),
            task_spec_sha256: Some("c".repeat(64)),
            parent_task_uid: None,
            subtask_uids: Vec::new(),
            dependency_task_uids: Vec::new(),
            approved_requirement_ids: vec!["REQ-1".into()],
            phase: TaskPhase::Repairing,
            revision: 7,
            approved_plan_sha256: "d".repeat(64),
            implementation_sha256: Some(diff_hash.clone()),
            reviewed_code_head_sha: Some("e".repeat(40)),
            reviewed_code_subject_sha256: Some(review_subject_hash.clone()),
            code_review: Some(GateReceipt {
                receipt_uid: receipt_uid.into(),
                subject_uid: lifecycle_uid.into(),
                subject_sha256: diff_hash,
                actor: GateActor::IndependentReviewer,
                decision: GateDecision::ChangesRequested,
                recorded_at_unix_ms: 10,
                evidence_refs: vec!["synthetic-review".into()],
                prompt_sha256: None,
                prompt_manifest: None,
                reviewer_run_id: Some("review-run".into()),
                author_run_id: Some("author-run".into()),
                reviewer_session_id: Some("review-session".into()),
                author_session_id: Some("author-session".into()),
            }),
            review_history: Vec::new(),
            repair_attempts: 3,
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
        let binding = ConsolidatedRepairApprovalBinding {
            task_uid: lifecycle_uid.into(),
            task_revision: 7,
            review_receipt_uid: "00000000-0000-4000-8000-000000000103".into(),
            review_subject_sha256: review_subject_hash.clone(),
        };
        assert!(rendered_binding_matches_task(&task, planning_uid, &binding));
        assert!(!rendered_binding_matches_task(
            &task,
            lifecycle_uid,
            &binding
        ));
        let mut stale = binding.clone();
        stale.task_uid = planning_uid.into();
        assert!(!rendered_binding_matches_task(&task, planning_uid, &stale));
        stale = binding.clone();
        stale.review_subject_sha256 = "f".repeat(64);
        assert!(!rendered_binding_matches_task(&task, planning_uid, &stale));
        stale = binding;
        stale.task_revision += 1;
        assert!(!rendered_binding_matches_task(&task, planning_uid, &stale));
    }
}
