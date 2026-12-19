use super::{
    code_review, runtime_qa_evidence,
    task_relations::{relation_for_planning_uid, unavailable_relation},
};
use crate::{app::session::Project, core::lifecycle::LifecycleStore};

pub fn for_ticket(
    project: &Project,
    ticket: &str,
) -> (
    Option<crate::ui::task_detail::LifecycleView>,
    Option<String>,
) {
    let Some(document) = project
        .task_documents
        .iter()
        .find(|document| document.path == ticket)
    else {
        return (None, None);
    };
    let Some(planning_item_uid) = document
        .identity
        .as_ref()
        .map(|identity| identity.uid.as_str())
    else {
        return (None, None);
    };
    let lifecycle = LifecycleStore::new(&project.state.planning_store);
    let task = match lifecycle.task_for_planning_item(planning_item_uid) {
        Ok(Some(task)) => task,
        Ok(None) => return (None, None),
        Err(error) => return (None, Some(error.to_string())),
    };
    let feature = match lifecycle.load_feature(&task.feature_uid) {
        Ok(feature) => feature,
        Err(error) => return (None, Some(error.to_string())),
    };
    let spec_revision = match lifecycle.load_spec_revision(&task.feature_uid) {
        Ok(revision) => revision,
        Err(error) => return (None, Some(error.to_string())),
    };
    let pending_spec_triggers = match lifecycle.list_spec_sync_queue(&task.feature_uid, false) {
        Ok(entries) => entries.len(),
        Err(error) => return (None, Some(error.to_string())),
    };
    let parent_task =
        task.parent_task_uid
            .as_deref()
            .map(|parent_uid| match lifecycle.load_task(parent_uid) {
                Ok(parent) => parent
                    .planning_item_uid
                    .as_deref()
                    .and_then(|uid| relation_for_planning_uid(project, Some(uid)))
                    .unwrap_or_else(|| unavailable_relation(parent_uid)),
                Err(_) => unavailable_relation(parent_uid),
            });
    let dependency_uids = document
        .metadata
        .as_ref()
        .into_iter()
        .flat_map(|metadata| metadata.dependency_uids.iter())
        .cloned()
        .collect::<std::collections::BTreeSet<_>>();
    let dependencies = dependency_uids
        .iter()
        .map(|uid| {
            relation_for_planning_uid(project, Some(uid))
                .unwrap_or_else(|| unavailable_relation(uid))
        })
        .collect();
    let subtask_uids = project
        .task_documents
        .iter()
        .filter(|candidate| {
            candidate.metadata.as_ref().is_some_and(|metadata| {
                metadata.parent_task_uid.as_deref() == Some(planning_item_uid)
            })
        })
        .filter_map(|child| child.metadata.as_ref().map(|metadata| metadata.uid.clone()))
        .collect::<std::collections::BTreeSet<_>>();
    let subtasks = subtask_uids
        .iter()
        .map(|uid| {
            relation_for_planning_uid(project, Some(uid))
                .unwrap_or_else(|| unavailable_relation(uid))
        })
        .collect();
    let specification_deltas = match lifecycle.spec_revision_history(&task.feature_uid) {
        Ok(history) => specification_deltas_for_task(history, &task.task_uid),
        Err(error) => return (None, Some(error.to_string())),
    };
    let pr_preparation = task
        .pr_work_item_uid
        .as_deref()
        .map(|uid| lifecycle.load_pr_preparation(uid))
        .transpose();
    let pr_preparation = match pr_preparation {
        Ok(preparation) => preparation,
        Err(error) => return (None, Some(error.to_string())),
    };
    let current_spec_hash =
        crate::core::lifecycle::product_spec::current_product_hash(&project.state.planning_store)
            .ok();
    let (runtime_qa_evidence, runtime_qa_evidence_error) =
        runtime_qa_evidence::for_task(project, &task);
    let current_implementation = match lifecycle.load_current_implementation(&task.feature_uid) {
        Ok(current) => current,
        Err(error) => return (None, Some(error.to_string())),
    };
    let deployment = match lifecycle.load_deployment_evidence(&task.feature_uid) {
        Ok(deployment) => deployment,
        Err(error) => return (None, Some(error.to_string())),
    };
    let deployed_spec_hash = deployment
        .as_ref()
        .zip(current_implementation.as_ref())
        .and_then(|(deployment, current)| deployment.deployed_spec_hash(current))
        .map(str::to_owned);
    let deployment_status = deployment
        .as_ref()
        .zip(current_implementation.as_ref())
        .filter(|(deployment, current)| deployment.matches_current(current))
        .map(|(deployment, _)| {
            deployment.state.clone().unwrap_or_else(|| {
                if deployment.deployment_id.is_some() {
                    "deployment found; status unavailable".into()
                } else {
                    "no matching production deployment".into()
                }
            })
        });
    let (current_code_review, code_review_load_error, code_review_dispositions) =
        code_review::details(project, &task);
    let failed_checklist = super::failed_checklist::for_task(project, ticket, &task);
    let failed_checklist_action_allowed = failed_checklist
        .as_ref()
        .is_none_or(super::failed_checklist::allows_evidence_correction_action);
    let terminal_evidence_correction = task
        .corrective_plan
        .as_ref()
        .and_then(|plan| plan.failed_checklist.as_ref())
        .is_some_and(|failed| failed.prior_plan.failed_checklist.is_some());
    let corrective_plan_adoption = if !failed_checklist_action_allowed {
        None
    } else if !terminal_evidence_correction
        && !failed_checklist
            .as_ref()
            .is_some_and(|checklist| checklist.evidence_correction)
        && task.can_offer_corrective_plan()
    {
        super::super::super::super::implementation_decision::validated_blocking_scope(
            project, &task,
        )
        .ok()
        .map(|(summary, review, blocking_finding_ids)| {
            crate::ui::task_detail::CorrectivePlanAdoptionBinding {
                task_uid: task.task_uid.clone(),
                planning_item_uid: planning_item_uid.to_owned(),
                task_revision: task.revision,
                rejected_head_sha: summary.head_sha,
                rejected_diff_sha256: summary.diff_hash,
                rejected_subject_sha256: summary.subject_hash,
                rejected_receipt_uid: review.receipt_uid,
                blocking_finding_ids,
                failed_checklist: None,
            }
        })
    } else {
        failed_checklist.and_then(|failed_checklist| {
            let (summary, review, blocking_finding_ids) =
                super::super::super::super::implementation_decision::validated_blocking_scope(
                    project, &task,
                )
                .ok()?;
            let mut checklist_finding_ids = failed_checklist
                .items
                .iter()
                .flat_map(|item| item.finding_ids.iter().cloned())
                .collect::<Vec<_>>();
            checklist_finding_ids.sort();
            checklist_finding_ids.dedup();
            let mut validated_finding_ids = blocking_finding_ids.clone();
            validated_finding_ids.sort();
            validated_finding_ids.dedup();
            if checklist_finding_ids != validated_finding_ids
                || summary.head_sha != task.reviewed_code_head_sha.as_deref()?
                || summary.diff_hash != task.implementation_sha256.as_deref()?
                || summary.subject_hash != task.reviewed_code_subject_sha256.as_deref()?
                || review.receipt_uid != task.code_review.as_ref()?.receipt_uid
            {
                return None;
            }
            Some(crate::ui::task_detail::CorrectivePlanAdoptionBinding {
                task_uid: task.task_uid.clone(),
                planning_item_uid: planning_item_uid.to_owned(),
                task_revision: task.revision,
                rejected_head_sha: summary.head_sha,
                rejected_diff_sha256: summary.diff_hash,
                rejected_subject_sha256: summary.subject_hash,
                rejected_receipt_uid: review.receipt_uid,
                blocking_finding_ids,
                failed_checklist: Some(failed_checklist),
            })
        })
    };
    (
        Some(crate::ui::task_detail::LifecycleView {
            task_uid: task.task_uid.clone(),
            feature_uid: task.feature_uid.clone(),
            feature_phase: feature.phase,
            task_phase: task.phase,
            parent_task_uid: task.parent_task_uid.clone(),
            parent_task,
            dependencies,
            subtasks,
            task_revision: task.revision,
            consolidated_repair_approval: (task.phase
                == crate::core::lifecycle::TaskPhase::Repairing
                && task.repair_budget_exhausted()
                && task.can_receive_consolidated_repair_approval())
            .then(|| {
                task.code_review
                    .as_ref()
                    .filter(|receipt| {
                        receipt.actor == crate::core::lifecycle::GateActor::IndependentReviewer
                            && receipt.decision
                                == crate::core::lifecycle::GateDecision::ChangesRequested
                    })
                    .zip(task.reviewed_code_subject_sha256.as_ref())
                    .map(|(receipt, subject)| {
                        crate::ui::task_detail::ConsolidatedRepairApprovalBinding {
                            task_uid: task.task_uid.clone(),
                            task_revision: task.revision,
                            review_receipt_uid: receipt.receipt_uid.clone(),
                            review_subject_sha256: subject.clone(),
                        }
                    })
            })
            .flatten(),
            corrective_plan_adoption,
            code_review: task.code_review,
            code_review_attempts: task.review_history,
            current_code_review,
            code_review_dispositions,
            code_review_load_error,
            runtime_qa: task.runtime_qa,
            runtime_qa_run_id: task
                .qa_execution
                .as_ref()
                .filter(|execution| {
                    execution.status == crate::core::lifecycle::QaExecutionStatusV1::Completed
                        || (execution.status
                            == crate::core::lifecycle::QaExecutionStatusV1::Blocked
                            && execution.request.as_ref().is_some_and(|request| {
                                request.mode == crate::runtime_qa::QaRunMode::LegacyNonGating
                                    && execution.result_sha256.is_some()
                            }))
                })
                .and_then(|execution| execution.request.as_ref())
                .map(|request| request.qa_run_id.clone()),
            spec_reconciliation: task.spec_reconciliation,
            current_spec_hash,
            implementation_head_sha: spec_revision
                .as_ref()
                .and_then(|revision| revision.implementation_head_sha.clone())
                .or(task.reviewed_code_head_sha),
            approved_target_hash: spec_revision
                .as_ref()
                .and_then(|revision| revision.approved_target_hash.clone())
                .or(feature.approved_plan_sha256),
            deployed_spec_hash,
            deployment_status,
            deployment_observed_at_ms: deployment
                .as_ref()
                .zip(current_implementation.as_ref())
                .filter(|(deployment, current)| deployment.matches_current(current))
                .map(|(deployment, _)| deployment.observed_at_ms),
            spec_revision: spec_revision.as_ref().map(|revision| revision.seq),
            spec_status: spec_revision.map(|revision| revision.reconciliation_status),
            pending_spec_triggers,
            specification_deltas,
            pull_request_status: pr_preparation.as_ref().map(|pr| pr.status),
            merged_commit_sha: pr_preparation.and_then(|pr| pr.merged_commit_sha),
            runtime_qa_evidence,
            runtime_qa_evidence_error,
            runtime_qa_applicability: task
                .qa_execution
                .as_ref()
                .and_then(|execution| execution.applicability.clone()),
        }),
        None,
    )
}

pub(super) fn specification_deltas_for_task(
    history: Vec<(
        crate::core::lifecycle::SpecRevisionV1,
        Vec<crate::core::lifecycle::SpecDeltaRecordV1>,
    )>,
    task_uid: &str,
) -> Vec<(u64, crate::core::lifecycle::SpecDeltaRecordV1)> {
    history
        .into_iter()
        .flat_map(|(revision, deltas)| {
            deltas
                .into_iter()
                .filter(|delta| {
                    delta.affected_task_ids.iter().any(|uid| uid == task_uid)
                        || delta.followup_ids.iter().any(|uid| uid == task_uid)
                })
                .map(move |delta| (revision.seq, delta))
        })
        .collect()
}
