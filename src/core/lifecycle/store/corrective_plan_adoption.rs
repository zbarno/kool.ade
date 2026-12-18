pub(in crate::core::lifecycle::store) mod failed_checklist;
pub(in crate::core::lifecycle) use failed_checklist::validate_consumed_retry_context;

use crate::{
    artifacts::planning_store::{PlanningStore, StoreError},
    core::{
        lifecycle::{ConsolidatedRepairAuthorizationV1, LifecycleEventKind, TaskEvent, TaskRecord},
        planning_work::{self, TaskDecisionRecordV1, TaskDecisionStatusV1, Work},
    },
};

use super::{
    LifecycleStore, Snapshot,
    records::{
        AdditionalTransition, EventProjection, append_transition_with_record_changes, event_path,
        event_record, now_unix_ms, task_actor, task_path,
    },
};

impl LifecycleStore<'_> {
    /// Atomically adopts a corrective plan and records its explicit direction.
    pub fn adopt_corrective_plan(
        &self,
        task_uid: &str,
        expected_revision: u64,
        event_uid: &str,
        decision: TaskDecisionRecordV1,
        proposal: Box<TaskEvent>,
    ) -> Result<TaskRecord, StoreError> {
        adopt(
            self.store,
            task_uid,
            expected_revision,
            event_uid,
            decision,
            *proposal,
        )
    }

    /// Atomically adopts the one checklist-specific recovery after a fresh
    /// independent rejection of the terminal corrective plan.
    pub fn adopt_failed_checklist_remediation(
        &self,
        task_uid: &str,
        expected_revision: u64,
        event_uid: &str,
        ticket: &str,
        decision: TaskDecisionRecordV1,
        proposal: (
            Box<crate::core::lifecycle::ConsolidatedRepairAuthorizationV1>,
            Box<crate::core::lifecycle::CorrectivePlanV1>,
        ),
    ) -> Result<TaskRecord, StoreError> {
        failed_checklist::adopt(
            self.store,
            task_uid,
            expected_revision,
            event_uid,
            ticket,
            decision,
            proposal,
        )
    }
}

fn adopt(
    store: &PlanningStore,
    task_uid: &str,
    expected_revision: u64,
    event_uid: &str,
    decision: TaskDecisionRecordV1,
    proposal: TaskEvent,
) -> Result<TaskRecord, StoreError> {
    let TaskEvent::CorrectivePlanAdopted {
        authorization,
        plan,
    } = &proposal
    else {
        return Err(invalid(
            "dedicated corrective adoption requires its matching event",
        ));
    };
    let task_record_path = task_path(task_uid);
    let (mut snapshot, actual_revision) =
        store.read_record::<Snapshot<TaskRecord>>(&task_record_path)?;
    if actual_revision != expected_revision || snapshot.revision != expected_revision {
        return Err(super::records::stale(
            &task_record_path,
            expected_revision,
            actual_revision,
        ));
    }
    let task = &snapshot.record;
    if snapshot.uid != task_uid || task.task_uid != task_uid || !task.can_offer_corrective_plan() {
        return Err(invalid("corrective plan task is stale or ineligible"));
    }
    let intent_uid = decision.task_intent_uid.as_str();
    let mut work = planning_work::load(store).map_err(|error| {
        invalid(&format!(
            "TaskIntent records could not be validated: {error:#}"
        ))
    })?;
    let root_index = unique_root_index(&work, intent_uid)?;
    let root = &work[root_index];
    let planning_item_uid = task
        .planning_item_uid
        .as_deref()
        .ok_or_else(|| invalid("corrective adoption has no planning item identity"))?;
    require_distinct_identities(&[task_uid, planning_item_uid, intent_uid, &task.feature_uid])?;
    if root.task_intent_root_uid() != Some(intent_uid)
        || root.task_intent_cycle_uid != decision.task_intent_cycle_uid
        || root
            .feature_uid
            .as_deref()
            .is_some_and(|feature_uid| feature_uid != task.feature_uid)
    {
        return Err(invalid(
            "TaskIntent owner, cycle, or feature binding changed",
        ));
    }
    if decision.task_uid != task.task_uid
        || decision.feature_uid != task.feature_uid
        || decision.task_spec_sha256 != task.task_spec_sha256.clone().unwrap_or_default()
        || decision.approved_plan_sha256 != task.approved_plan_sha256
        || decision.affected_requirement_ids != task.approved_requirement_ids
        || decision.source != planning_work::TaskDecisionSourceV1::ExplicitImplementationDirection
        || decision.authority != crate::core::lifecycle::GateActor::User
        || decision.status != TaskDecisionStatusV1::Active
    {
        return Err(invalid(
            "proposed user direction does not match the current task",
        ));
    }
    decision
        .validate()
        .map_err(|error| invalid(&format!("proposed user direction is malformed: {error:#}")))?;
    let expected_decision_revision = root
        .record_revision
        .checked_add(1)
        .ok_or_else(|| invalid("TaskIntent decision revision is exhausted"))?;
    if decision.created_revision != expected_decision_revision
        || authorization.direction_revision != expected_decision_revision
    {
        return Err(invalid("TaskIntent owner revision changed before adoption"));
    }
    if work
        .iter()
        .flat_map(|owner| owner.task_decisions.iter())
        .any(|prior| prior.decision_uid == decision.decision_uid)
    {
        return Err(invalid("proposed decision identity is already in use"));
    }
    validate_authorization(&decision, authorization, plan, task)?;

    let root = &mut work[root_index];
    root.task_decisions.push(decision.clone());
    let bundle = planning_work::task_decision_bundle(
        &root.task_decisions,
        &task.task_uid,
        &root.uid,
        root.task_intent_cycle_uid.as_deref(),
        &task.feature_uid,
        task.task_spec_sha256.as_deref().unwrap_or_default(),
        &task.approved_plan_sha256,
    )
    .map_err(|error| invalid(&format!("active task directions are invalid: {error:#}")))?
    .ok_or_else(|| invalid("proposed task direction was not retained"))?;
    if bundle.latest_decision_uid != decision.decision_uid {
        return Err(invalid(
            "proposed direction is not the latest active task decision",
        ));
    }
    super::consolidated_repair::validate_corrective_plan_in_work(
        store,
        task,
        authorization,
        plan,
        &work,
    )?;

    snapshot
        .record
        .apply(expected_revision, proposal.clone())
        .map_err(StoreError::MalformedState)?;
    snapshot.revision = snapshot.record.revision;
    snapshot.updated_at_ms = now_unix_ms();
    let event_path = event_path(event_uid)?;
    let event = event_record(
        event_uid,
        &snapshot.record.feature_uid,
        Some(task_uid),
        expected_revision,
        task_actor(&proposal),
        LifecycleEventKind::Task(proposal),
        EventProjection::default(),
    )?;
    let (work_changes, work_checks) =
        planning_work::record_changes(store, &[work[root_index].clone()]).map_err(|error| {
            invalid(&format!(
                "TaskIntent changes could not be prepared: {error:#}"
            ))
        })?;
    if work_changes.len() != 1 {
        return Err(invalid(
            "corrective adoption must update exactly one TaskIntent root",
        ));
    }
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

fn validate_authorization(
    decision: &TaskDecisionRecordV1,
    authorization: &ConsolidatedRepairAuthorizationV1,
    plan: &crate::core::lifecycle::CorrectivePlanV1,
    task: &TaskRecord,
) -> Result<(), StoreError> {
    if authorization.direction_decision_uid != decision.decision_uid
        || authorization.direction_revision != decision.created_revision
        || authorization.direction_created_at_unix_ms != decision.created_at_unix_ms
        || authorization.direction_sha256 != decision.authorization_receipt.subject_sha256
        || authorization.source_message_id != decision.source_message_id
        || authorization.source_context_sha256 != decision.source_context_sha256
        || authorization.task_uid != decision.task_uid
        || authorization.approved_plan_sha256 != decision.approved_plan_sha256
        || plan.decision_uid != decision.decision_uid
        || plan.source_message_id != decision.source_message_id
        || plan.source_context_sha256 != decision.source_context_sha256
        || plan.direction_sha256 != decision.authorization_receipt.subject_sha256
        || plan.task_spec_sha256 != decision.task_spec_sha256
        || plan.approved_plan_sha256 != decision.approved_plan_sha256
        || plan.prior_grant
            != *task
                .consolidated_repair
                .as_ref()
                .ok_or_else(|| invalid("the consumed prior repair grant is missing"))?
        || !task.can_adopt_corrective_plan(authorization, plan)
    {
        return Err(invalid(
            "corrective plan approval bindings are stale or malformed",
        ));
    }
    Ok(())
}

fn unique_root_index(work: &[Work], uid: &str) -> Result<usize, StoreError> {
    let mut matches = work.iter().enumerate().filter(|(_, item)| {
        item.uid == uid
            && item.parent_uid.is_none()
            && item.kind.starts_task_intent()
            && item.task_intent_root_uid() == Some(uid)
    });
    let Some((index, _)) = matches.next() else {
        return Err(invalid("current TaskIntent decision owner is missing"));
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
            "ticket, TaskIntent, feature, and lifecycle identities must be distinct",
        ));
    }
    Ok(())
}

fn invalid(message: &str) -> StoreError {
    StoreError::MalformedState(message.to_owned())
}
