mod direction;
mod dispatch;
mod evidence;
#[cfg(test)]
#[path = "failed_checklist_tests.rs"]
mod tests;

use crate::{
    artifacts::planning_store::{PlanningStore, StoreError},
    core::{
        implementation,
        lifecycle::{
            ConsolidatedRepairAuthorizationV1, CorrectivePlanV1, LifecycleEventKind, TaskEvent,
            TaskRecord,
        },
        planning_work::{self, TaskDecisionRecordV1, Work},
    },
};

use direction::{decision_bundle, validate_new_decision, validate_root_binding};
use evidence::alias_proof::validate_alias_proof;
use evidence::{evidence_pairs, validate_current_findings, validate_disposition_work};

pub(in crate::core::lifecycle::store) use dispatch::revalidate_dispatch;
pub(in crate::core::lifecycle) use dispatch::validate_consumed_retry_context;
use dispatch::validate_grant_generations;

use super::super::{
    Snapshot,
    records::{
        AdditionalTransition, append_transition_with_record_changes, event_path, event_record,
        now_unix_ms, task_actor, task_path,
    },
};

pub(super) fn adopt(
    store: &PlanningStore,
    task_uid: &str,
    expected_revision: u64,
    event_uid: &str,
    ticket: &str,
    decision: TaskDecisionRecordV1,
    proposal: (
        Box<ConsolidatedRepairAuthorizationV1>,
        Box<CorrectivePlanV1>,
    ),
) -> Result<TaskRecord, StoreError> {
    let task_record_path = task_path(task_uid);
    let (mut snapshot, actual_revision) =
        store.read_record::<Snapshot<TaskRecord>>(&task_record_path)?;
    if actual_revision != expected_revision || snapshot.revision != expected_revision {
        return Err(super::super::records::stale(
            &task_record_path,
            expected_revision,
            actual_revision,
        ));
    }
    let task = &snapshot.record;
    if snapshot.uid != task_uid || task.task_uid != task_uid {
        return Err(invalid("failed-checklist task identity is stale"));
    }
    task.validate().map_err(StoreError::MalformedState)?;
    let prior_plan = task
        .corrective_plan
        .as_ref()
        .ok_or_else(|| invalid("failed-checklist adoption has no prior plan"))?;
    let planning_item_uid = task
        .planning_item_uid
        .as_deref()
        .ok_or_else(|| invalid("failed-checklist task has no planning item identity"))?;
    let plan = proposal.1.as_ref();
    let failed = plan
        .failed_checklist
        .as_deref()
        .ok_or_else(|| invalid("failed-checklist proposal has no evidence record"))?;
    let parsed_items = crate::core::lifecycle::CorrectivePlanItemV1::parse_direction(
        &decision.decision_uid,
        &failed.revised_direction_text,
    )
    .map_err(|_| invalid("revised checklist direction is invalid"))?;
    if decision.text != failed.revised_direction_text || parsed_items != proposal.1.items {
        return Err(invalid(
            "revised direction does not exactly define the proposed checklist",
        ));
    }

    let mut work = planning_work::load(store)
        .map_err(|_| invalid("TaskIntent records could not be validated"))?;
    let root_index = unique_root_index(&work, &decision.task_intent_uid)?;
    let root = &work[root_index];
    validate_root_binding(root, task, &decision)?;
    evidence::validate_planning_document(store, &work, planning_item_uid, task, &root.uid)?;
    require_distinct_identities(&[task_uid, planning_item_uid, &task.feature_uid, &root.uid])?;
    for record in &root.task_decisions {
        record
            .validate()
            .map_err(|_| invalid("TaskIntent direction is malformed"))?;
    }
    let old_directions = decision_bundle(root, task)?;
    let prior_direction = old_directions.latest_direction;
    if prior_direction.decision_uid != prior_plan.decision_uid {
        return Err(invalid("prior corrective direction is no longer latest"));
    }

    let current_grant = task
        .consolidated_repair
        .as_ref()
        .cloned()
        .ok_or_else(|| invalid("current corrective-plan grant is missing"))?;
    let oldest_grant = prior_plan.prior_grant.clone();
    let original_grant = failed
        .prior_plan
        .failed_checklist
        .as_deref()
        .map(|nested| nested.prior_plan.prior_grant.clone());
    let include_original_grant = original_grant.is_some();
    validate_new_decision(&decision, task, root, &prior_direction, &proposal.0)?;
    if work
        .iter()
        .flat_map(|owner| owner.task_decisions.iter())
        .any(|prior| prior.decision_uid == decision.decision_uid)
    {
        return Err(invalid("proposed decision identity is already in use"));
    }

    if failed.prior_plan.as_ref() != prior_plan {
        return Err(invalid(
            "failed-checklist proposal does not preserve the current plan",
        ));
    }
    let evidence = implementation::failed_checklist_evidence(store, ticket, task)
        .map_err(|_| invalid("failed-checklist evidence is unavailable"))?;
    if evidence.review_sha256 != failed.review_receipt_sha256 {
        return Err(invalid("failed-checklist receipt digest is stale"));
    }
    let pairs = evidence_pairs(&evidence.pairs, failed.prior_plan.as_ref())?;
    validate_alias_proof(
        &evidence.alias_proofs,
        &evidence.failed_item_indexes,
        failed.prior_plan.as_ref(),
    )?;
    let summary = implementation::manager_findings_for_task(&store.root, ticket, planning_item_uid)
        .map_err(|_| invalid("current review findings are unavailable"))?
        .ok_or_else(|| invalid("current review findings are missing"))?;
    validate_current_findings(&summary, plan, task, planning_item_uid)?;
    let disposition_checks = validate_disposition_work(
        store,
        &work,
        &root.uid,
        task,
        planning_item_uid,
        &summary,
        &pairs,
    )?;

    let (authorization, plan) = proposal;
    let event = TaskEvent::FailedChecklistRemediationProposed { plan: plan.clone() };
    snapshot
        .record
        .adopt_failed_checklist_remediation(
            expected_revision,
            *authorization,
            *plan,
            crate::core::lifecycle::FailedChecklistAdoptionEvidence {
                validated_failed_pairs: &pairs,
                review_receipt_sha256: &evidence.review_sha256,
            },
            &prior_direction,
            &decision,
        )
        .map_err(StoreError::MalformedState)?;
    snapshot.revision = snapshot.record.revision;
    snapshot.updated_at_ms = now_unix_ms();

    work[root_index].task_decisions.push(decision);
    let mut grants = vec![
        snapshot
            .record
            .consolidated_repair
            .as_ref()
            .ok_or_else(|| invalid("adopted corrective-plan grant is missing"))?,
        &current_grant,
        &oldest_grant,
    ];
    if let Some(original) = original_grant.as_ref() {
        grants.push(original);
    }
    validate_grant_generations(
        store,
        &work,
        &snapshot.record,
        &grants,
        include_original_grant,
    )?;
    let root = &mut work[root_index];
    let directions = decision_bundle(root, &snapshot.record)?;
    if directions.latest_decision_uid
        != snapshot
            .record
            .consolidated_repair
            .as_ref()
            .map(|grant| grant.direction_decision_uid.clone())
            .unwrap_or_default()
    {
        return Err(invalid(
            "adopted direction is not the latest active decision",
        ));
    }
    let updated_root = root.clone();
    let adopted_authorization = snapshot
        .record
        .consolidated_repair
        .as_ref()
        .ok_or_else(|| invalid("adopted corrective-plan grant is missing"))?;
    let adopted_plan = snapshot
        .record
        .corrective_plan
        .as_ref()
        .ok_or_else(|| invalid("adopted corrective plan is missing"))?;
    super::super::consolidated_repair::validate_corrective_plan_in_work(
        store,
        &snapshot.record,
        adopted_authorization,
        adopted_plan,
        &work,
    )?;
    let (work_changes, mut work_checks) = planning_work::record_changes(store, &[updated_root])
        .map_err(|_| invalid("TaskIntent changes could not be prepared"))?;
    if work_changes.len() != 1 {
        return Err(invalid(
            "failed-checklist adoption must update one TaskIntent root",
        ));
    }
    work_checks.extend(disposition_checks);

    let event_path = event_path(event_uid)?;
    let event = event_record(
        event_uid,
        &snapshot.record.feature_uid,
        Some(task_uid),
        expected_revision,
        task_actor(&event),
        LifecycleEventKind::Task(event),
        Default::default(),
    )?;
    append_transition_with_record_changes(
        store,
        &task_record_path,
        &snapshot,
        expected_revision,
        event_path,
        event,
        AdditionalTransition {
            changes: work_changes,
            checks: work_checks,
        },
    )?;
    Ok(snapshot.record)
}

fn unique_root_index(work: &[Work], uid: &str) -> Result<usize, StoreError> {
    let mut matches = work.iter().enumerate().filter(|(_, item)| {
        item.uid == uid
            && item.parent_uid.is_none()
            && item.kind.starts_task_intent()
            && item.task_intent_root_uid() == Some(uid)
    });
    let Some((index, _)) = matches.next() else {
        return Err(invalid("TaskIntent decision owner is missing"));
    };
    if matches.next().is_some() {
        return Err(invalid("TaskIntent decision owner is ambiguous"));
    }
    Ok(index)
}

fn require_distinct_identities(identities: &[&str]) -> Result<(), StoreError> {
    if identities
        .iter()
        .enumerate()
        .any(|(index, identity)| identities[..index].iter().any(|prior| prior == identity))
    {
        return Err(invalid(
            "task, planning item, feature, and root identities must be distinct",
        ));
    }
    Ok(())
}

fn invalid(message: &str) -> StoreError {
    StoreError::MalformedState(message.to_owned())
}
