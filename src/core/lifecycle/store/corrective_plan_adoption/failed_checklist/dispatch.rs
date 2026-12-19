use crate::{
    artifacts::{
        planning_store::{PlanningStore, RecordRevisionCheck, StoreError},
        task_docs,
    },
    core::{
        implementation,
        lifecycle::{ConsolidatedRepairAuthorizationV1, TaskEvent, TaskRecord},
        planning_work::Work,
    },
};
use std::collections::BTreeSet;

use super::evidence::{alias_proof::validate_alias_proof, evidence_pairs};
mod batch;
mod current_ticket;
mod grant_generations;
use current_ticket::{select_current_ticket, state_is_bound_to_ticket};
pub(in crate::core::lifecycle::store::corrective_plan_adoption::failed_checklist) use grant_generations::validate_grant_generations;
#[cfg(test)]
pub(in crate::core::lifecycle::store::corrective_plan_adoption::failed_checklist) use grant_generations::validate_grant_generations_for_owner;

pub(super) use batch::finding_evidence_id;

pub(in crate::core::lifecycle::store) fn revalidate_dispatch(
    store: &PlanningStore,
    task: &TaskRecord,
    authorization: &ConsolidatedRepairAuthorizationV1,
    event: &TaskEvent,
    work: &[Work],
) -> Result<Vec<RecordRevisionCheck>, StoreError> {
    let TaskEvent::ConsolidatedRepairDispatchClaimed {
        review_subject_sha256,
        reviewed_head_sha,
        blocking_finding_ids,
    } = event
    else {
        return Ok(Vec::new());
    };
    let plan = task
        .corrective_plan
        .as_ref()
        .filter(|plan| plan.failed_checklist.is_some());
    let Some(plan) = plan else {
        return Ok(Vec::new());
    };
    let failed = plan.failed_checklist.as_deref().expect("filtered above");
    task.validate().map_err(StoreError::MalformedState)?;
    let planning_item_uid = task
        .planning_item_uid
        .as_deref()
        .ok_or_else(|| invalid("failed-checklist dispatch has no planning item identity"))?;
    if authorization.consumed
        || authorization.corrective_plan.is_none()
        || authorization.task_uid != task.task_uid
        || authorization.approved_plan_sha256 != task.approved_plan_sha256
        || failed.prior_decision_uid != failed.prior_plan.decision_uid
        || failed.prior_plan.prior_grant == plan.prior_grant
        || plan.prior_grant == *authorization
        || failed.prior_plan.prior_grant == *authorization
        || authorization.prior_review_bindings != plan.prior_review_bindings
        || review_subject_sha256 != &authorization.review_subject_sha256
        || reviewed_head_sha != &authorization.reviewed_head_sha
        || !same_ids(blocking_finding_ids, &authorization.blocking_finding_ids)
    {
        return Err(invalid("failed-checklist dispatch authority is stale"));
    }
    super::super::super::consolidated_repair::validate_corrective_plan(
        store,
        task,
        authorization,
        plan,
    )?;
    let include_original_grant = failed.prior_plan.failed_checklist.is_some();
    let mut grants = vec![
        authorization,
        &plan.prior_grant,
        &failed.prior_plan.prior_grant,
    ];
    if let Some(original) = failed
        .prior_plan
        .failed_checklist
        .as_deref()
        .map(|nested| &nested.prior_plan.prior_grant)
    {
        grants.push(original);
    }
    validate_grant_generations(store, work, task, &grants, include_original_grant)?;

    let workflow =
        task_docs::load_workflow(store).map_err(|_| invalid("planning workflow is unavailable"))?;
    let docs = task_docs::load_board(store, &workflow);
    let current_ticket = select_current_ticket(&docs, planning_item_uid)?.clone();
    let metadata = current_ticket
        .metadata
        .as_ref()
        .ok_or_else(|| invalid("current ticket metadata is missing"))?;
    let state_dir = implementation::state_dir_for_task(
        &store.root,
        &current_ticket.path,
        Some(planning_item_uid),
    )
    .map_err(|_| invalid("Manager repair state is unavailable"))?;
    let state = implementation::read_state_file(&state_dir.join("state.json"))
        .map_err(|_| invalid("Manager repair state is unavailable"))?;
    if !state_is_bound_to_ticket(
        state.task_uid.as_deref(),
        state.repository_id.as_deref(),
        planning_item_uid,
        &metadata.repository_id,
    ) {
        return Err(invalid("Manager repair state is bound to another ticket"));
    }
    let evidence = implementation::failed_checklist_evidence(store, &current_ticket.path, task)
        .map_err(|_| invalid("failed-checklist evidence is unavailable"))?;
    if evidence.review_sha256 != failed.review_receipt_sha256 {
        return Err(invalid("failed-checklist receipt digest is stale"));
    }
    validate_alias_proof(
        &evidence.alias_proofs,
        &evidence.failed_item_indexes,
        &failed.prior_plan,
    )?;
    let mut expected_bindings = evidence_pairs(&evidence.pairs, &failed.prior_plan)?;
    let mut recorded_bindings = failed.bindings.clone();
    expected_bindings.sort_by(binding_order);
    recorded_bindings.sort_by(binding_order);
    if expected_bindings != recorded_bindings {
        return Err(invalid("failed-checklist binding pairs are stale"));
    }

    let summary = implementation::manager_findings_for_task(
        &store.root,
        &current_ticket.path,
        planning_item_uid,
    )
    .map_err(|_| invalid("current review findings are unavailable"))?
    .ok_or_else(|| invalid("current review findings are missing"))?;
    let receipt_binding = implementation::receipt_binding(&summary);
    let blockers = summary
        .findings
        .iter()
        .filter(|finding| {
            finding.scope == Some(crate::harness::prompt_catalog::FindingScopeV1::Blocking)
        })
        .collect::<Vec<_>>();
    let blocker_ids = blockers
        .iter()
        .map(|finding| finding.id.clone())
        .collect::<BTreeSet<_>>();
    if summary.pass
        || summary.task_uid != planning_item_uid
        || blocker_ids.len() != blockers.len()
        || !same_ids(
            &blocker_ids.into_iter().collect::<Vec<_>>(),
            blocking_finding_ids,
        )
        || summary.subject_hash != authorization.review_subject_sha256
        || summary.head_sha != authorization.reviewed_head_sha
        || summary.diff_hash != authorization.review_diff_sha256
        || failed.blocking_finding_ids != authorization.blocking_finding_ids
    {
        return Err(invalid("current blocking finding set changed"));
    }

    let context = state
        .manager_repair_context
        .as_ref()
        .ok_or_else(|| invalid("Manager repair context is missing"))?;
    let checks = batch::validate_batch_context(
        store,
        work,
        task,
        batch::BatchContext {
            planning_item_uid,
            context,
            receipt_binding: &receipt_binding,
            summary: &summary,
            blockers: &blockers,
        },
        false,
    )?;
    Ok(checks)
}

pub(in crate::core::lifecycle) fn validate_consumed_retry_context(
    store: &PlanningStore,
    task: &TaskRecord,
    context: &implementation::ManagerRepairContextV1,
    summary: &implementation::ManagerCodeReviewFindings,
    work: &[Work],
) -> Result<(), StoreError> {
    let authorization = task
        .consolidated_repair
        .as_ref()
        .filter(|authorization| authorization.consumed && authorization.corrective_plan.is_some())
        .ok_or_else(|| invalid("failed-checklist repair retry is not consumed"))?;
    let failed = task
        .corrective_plan
        .as_ref()
        .and_then(|plan| plan.failed_checklist.as_deref())
        .ok_or_else(|| invalid("repair retry is not a failed-checklist amendment"))?;
    let blockers = summary
        .findings
        .iter()
        .filter(|finding| {
            finding.scope == Some(crate::harness::prompt_catalog::FindingScopeV1::Blocking)
        })
        .collect::<Vec<_>>();
    let blocker_ids = blockers
        .iter()
        .map(|finding| finding.id.clone())
        .collect::<BTreeSet<_>>();
    let authorized_ids = authorization
        .blocking_finding_ids
        .iter()
        .cloned()
        .collect::<BTreeSet<_>>();
    let failed_ids = failed
        .blocking_finding_ids
        .iter()
        .cloned()
        .collect::<BTreeSet<_>>();
    if summary.pass
        || summary.task_uid != task.planning_item_uid.as_deref().unwrap_or_default()
        || blocker_ids.len() != blockers.len()
        || authorized_ids.len() != authorization.blocking_finding_ids.len()
        || failed_ids.len() != failed.blocking_finding_ids.len()
        || blocker_ids != authorized_ids
        || blocker_ids != failed_ids
        || summary.subject_hash != authorization.review_subject_sha256
        || summary.head_sha != authorization.reviewed_head_sha
        || summary.diff_hash != authorization.review_diff_sha256
    {
        return Err(invalid("failed-checklist retry findings are stale"));
    }
    let planning_item_uid = task
        .planning_item_uid
        .as_deref()
        .ok_or_else(|| invalid("failed-checklist retry has no planning item identity"))?;
    let receipt_binding = implementation::receipt_binding(summary);
    batch::validate_batch_context(
        store,
        work,
        task,
        batch::BatchContext {
            planning_item_uid,
            context,
            receipt_binding: &receipt_binding,
            summary,
            blockers: &blockers,
        },
        true,
    )?;
    Ok(())
}

fn binding_order(
    left: &crate::core::lifecycle::FailedChecklistFindingBindingV1,
    right: &crate::core::lifecycle::FailedChecklistFindingBindingV1,
) -> std::cmp::Ordering {
    (left.prior_item_index, &left.finding_id).cmp(&(right.prior_item_index, &right.finding_id))
}

fn same_ids(left: &[String], right: &[String]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let left_set = left.iter().collect::<BTreeSet<_>>();
    let right_set = right.iter().collect::<BTreeSet<_>>();
    left_set.len() == left.len() && right_set.len() == right.len() && left_set == right_set
}

fn invalid(message: &str) -> StoreError {
    StoreError::MalformedState(message.to_owned())
}

#[cfg(test)]
#[path = "dispatch_tests.rs"]
mod tests;
