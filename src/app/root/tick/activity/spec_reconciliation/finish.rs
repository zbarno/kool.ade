use super::{event_uid, hash_text, now_ms};
use crate::harness::prompt_catalog::SpecDeltaV1;
use crate::{
    app::session::Project,
    core::lifecycle::{GateActor, GateDecision, GateReceipt, LifecycleStore},
};

mod blocker;
mod history;
mod identity;
mod pr_observation;
mod summary;
pub(super) use blocker::record_blocker;
pub(super) use history::record_feature;
use summary::{delta_summary, hash_json};

pub(crate) fn record_user_approved_delta(
    project: &Project,
    task_uid: &str,
    proposal: &SpecDeltaV1,
    approval: &crate::core::lifecycle::SpecDeltaApprovalV1,
) -> Result<(), String> {
    history::record_user_approved_delta(project, task_uid, proposal, approval)
}

pub(super) fn finish(
    project: &mut Project,
    task_uid: String,
    expected_revision: u64,
    spec_sha256: String,
    post_completion_pr_refresh: bool,
    result: Result<crate::app::root::spec_reconciliation::SpecReconciliationOutcome, String>,
) {
    project.live_progress = Default::default();
    if post_completion_pr_refresh {
        pr_observation::finish(project, task_uid, expected_revision, spec_sha256, result);
        return;
    }
    let current_spec_sha256 =
        crate::core::lifecycle::product_spec::current_product_hash(&project.state.planning_store)
            .unwrap_or_default();
    match result {
        Err(reason) => {
            let schema_envelope_error =
                reason == "unknown field `schema_version`, expected `deltas` at line 2 column 18";
            if let Err(error) = history::record(&*project, &task_uid, None, Some(&reason), None) {
                project.activity.pending.push(format!(
                    "Specification event history for task {task_uid} could not be recorded: {error}"
                ));
            }
            let blocker_reason = if schema_envelope_error {
                format!("SpecReconciler schema-envelope recovery already attempted: {reason}")
            } else {
                format!("SpecReconciler did not complete: {reason}")
            };
            record_blocker(
                project,
                &task_uid,
                expected_revision,
                &spec_sha256,
                hash_text(&reason),
                blocker_reason,
                None,
            );
        }
        Ok(outcome) => {
            let proposal_sha256 = hash_json(&outcome.proposal)
                .unwrap_or_else(|| hash_text("invalid proposal serialization"));
            if outcome.task_uid != task_uid
                || outcome.expected_revision != expected_revision
                || outcome.spec_sha256 != spec_sha256
                || current_spec_sha256 != spec_sha256
            {
                record_blocker(
                    project,
                    &task_uid,
                    expected_revision,
                    &spec_sha256,
                    proposal_sha256,
                    "Current task or specification changed while reconciliation was running; rerun against the latest exact state.".into(),
                    None,
                );
                return;
            }
            if !outcome.proposal.deltas.is_empty() {
                let reason = delta_summary(&outcome.proposal);
                if let Err(error) = history::record(
                    &*project,
                    &task_uid,
                    Some(&outcome.proposal),
                    Some(&reason),
                    Some(&outcome.run_uid),
                ) {
                    project.activity.pending.push(format!(
                        "Specification deltas for task {task_uid} could not be durably recorded: {error}"
                    ));
                }
                record_blocker(
                    project,
                    &task_uid,
                    expected_revision,
                    &spec_sha256,
                    proposal_sha256,
                    reason,
                    serde_json::to_string(&outcome.proposal).ok(),
                );
                return;
            }
            let lifecycle = LifecycleStore::new(&project.state.planning_store);
            let task = match lifecycle.load_task(&task_uid) {
                Ok(task) if task.revision == expected_revision => task,
                Ok(_) => {
                    project.activity.pending.push(format!(
                        "SpecReconciler result for task {task_uid} is stale; no completion was recorded."
                    ));
                    return;
                }
                Err(error) => {
                    project.activity.pending.push(format!(
                        "SpecReconciler result for task {task_uid} could not be checked: {error}"
                    ));
                    return;
                }
            };
            let Some(review) = task.code_review.as_ref() else {
                project.activity.pending.push(format!(
                    "SpecReconciler result for task {task_uid} has no current code-review receipt."
                ));
                return;
            };
            let Some(qa_state) = task.qa_execution.as_ref() else {
                project.activity.pending.push(format!(
                    "SpecReconciler result for task {task_uid} has no current QA record."
                ));
                return;
            };
            let Some(request) = qa_state.request.as_ref() else {
                project.activity.pending.push(format!(
                    "SpecReconciler result for task {task_uid} has no exact QA request."
                ));
                return;
            };
            let Some(result_hash) = qa_state.result_sha256.as_deref() else {
                project.activity.pending.push(format!(
                    "SpecReconciler result for task {task_uid} has no persisted QA result hash."
                ));
                return;
            };
            let Some(evidence_hash) = qa_state.evidence_manifest_sha256.as_deref() else {
                project.activity.pending.push(format!(
                    "SpecReconciler result for task {task_uid} has no persisted QA evidence hash."
                ));
                return;
            };
            let Some(code_sha256) = task.implementation_sha256.as_deref() else {
                project.activity.pending.push(format!(
                    "SpecReconciler result for task {task_uid} has no reviewed diff identity."
                ));
                return;
            };
            let Some(reviewed_head_sha) = task.reviewed_code_head_sha.as_deref() else {
                project.activity.pending.push(format!(
                    "SpecReconciler result for task {task_uid} has no reviewed code head."
                ));
                return;
            };
            if let Err(error) = history::record(
                &*project,
                &task_uid,
                Some(&outcome.proposal),
                None,
                Some(&outcome.run_uid),
            ) {
                project.activity.pending.push(format!(
                    "Synchronized specification revision for task {task_uid} could not be recorded: {error}"
                ));
                return;
            }
            let receipt_uid = identity::spec_receipt_uid(
                &task_uid,
                code_sha256,
                reviewed_head_sha,
                &spec_sha256,
                &proposal_sha256,
            );
            // Reuse the current PR identity only for a persisted head refresh;
            // ordinary first completion derives it from the approved plan and
            // implementation subject, even if the task carries a placeholder.
            let existing_pr_work_uid = match lifecycle
                .publication_gate_refresh_pending(&task.feature_uid, &task_uid)
            {
                Ok(true) => task.pr_work_item_uid.as_deref(),
                Ok(false) => None,
                Err(error) => {
                    project.activity.pending.push(format!(
                        "Publication refresh state for task {task_uid} could not be checked: {error}"
                    ));
                    return;
                }
            };
            let pr_work_uid = identity::pr_work_item_uid(
                &task_uid,
                existing_pr_work_uid,
                &task.approved_plan_sha256,
                code_sha256,
            );
            let receipt = GateReceipt {
                receipt_uid,
                subject_uid: task_uid.clone(),
                subject_sha256: code_sha256.to_owned(),
                actor: GateActor::ApplicationPolicy,
                decision: GateDecision::Approved,
                recorded_at_unix_ms: now_ms(),
                evidence_refs: vec![
                    format!("plan:{}", task.approved_plan_sha256),
                    format!("code-review:{}", review.receipt_uid),
                    format!(
                        "code-review-subject:{}",
                        task.reviewed_code_subject_sha256
                            .as_deref()
                            .unwrap_or_default()
                    ),
                    format!("runtime-qa:{}/result:{result_hash}", request.qa_run_id),
                    format!("runtime-qa:{}/evidence:{evidence_hash}", request.qa_run_id),
                    format!("spec-reconciler:{}", outcome.prompt.identity_sha256()),
                    format!("current-spec:{spec_sha256}"),
                ],
                prompt_sha256: None,
                prompt_manifest: None,
                reviewer_run_id: None,
                author_run_id: None,
                reviewer_session_id: None,
                author_session_id: None,
            };
            let event_uid = event_uid(
                &task_uid,
                expected_revision,
                "spec-reconciled-v1",
                &proposal_sha256,
            );
            let reconciled = if task.parent_task_uid.is_some() {
                lifecycle.reconcile_subtask_specification(
                    &task_uid,
                    expected_revision,
                    &event_uid,
                    receipt,
                )
            } else {
                lifecycle.reconcile_specification(
                    &task_uid,
                    expected_revision,
                    &event_uid,
                    receipt,
                    &pr_work_uid,
                )
            };
            match reconciled {
                Ok(_) => {
                    let status = if task.parent_task_uid.is_some() {
                        "The subtask is Done and remains included in its parent task’s pull request."
                    } else {
                        "The standalone task is Done; lifecycle PR work is awaiting explicit authorization."
                    };
                    let message = format!(
                        "Specification reconciliation passed for task {}: no approved requirement delta was needed. {status}",
                        task.planning_item_uid.as_deref().unwrap_or(&task_uid)
                    );
                    project.activity.pending.push(message.clone());
                    project.remember_chat(vec![crate::domain::chatlog::ChatMessage::new(
                        crate::domain::chatlog::ChatRole::System,
                        message,
                        None,
                    )]);
                }
                Err(error) => project.activity.pending.push(format!(
                    "Specification reconciliation for task {task_uid} could not be committed: {error}"
                )),
            }
        }
    }
}
