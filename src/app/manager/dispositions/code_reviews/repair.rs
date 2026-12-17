use crate::{
    app::manager::catalog::code_reviews::{current_findings, receipt_binding},
    app::session::Project,
    core::{
        implementation::{self, ImplementationStatus, ManagerRepairContextV1},
        lifecycle::{LifecycleStore, TaskPhase},
        planning_work::{CodeReviewDispositionStatusV1, Work, WorkKind, WorkStatus},
    },
    harness::prompt_catalog::FindingScopeV1,
};
#[path = "repair/arbitration.rs"]
mod arbitration;
#[path = "repair/batching.rs"]
mod batching;
#[path = "repair/completion.rs"]
mod completion;
#[path = "repair/failure.rs"]
mod failure;
#[path = "repair/recovery.rs"]
mod recovery;

use batching::{
    consolidated_repair_authorized, is_current_assignment_candidate, mark_dispatch_attention,
    receipt_matches_repair, task_review_matches_repair,
};

fn durable_repair_direction_is_current(
    project: &Project,
    task: &crate::core::lifecycle::TaskRecord,
) -> anyhow::Result<bool> {
    let Some(authorization) = task.consolidated_repair.as_ref() else {
        return Ok(false);
    };
    let work = crate::core::planning_work::load(&project.state.planning_store)?;
    let mut roots = work.iter().filter(|item| {
        item.parent_uid.is_none()
            && item.kind.starts_task_intent()
            && item.task_intent_uid.as_deref() == Some(item.uid.as_str())
            && item
                .task_decisions
                .iter()
                .any(|decision| decision.decision_uid == authorization.direction_decision_uid)
    });
    let Some(root) = roots.next() else {
        return Ok(false);
    };
    let Some(decision) = root
        .task_decisions
        .iter()
        .find(|decision| decision.decision_uid == authorization.direction_decision_uid)
    else {
        return Ok(false);
    };
    let Some(task_spec_sha256) = task.task_spec_sha256.as_deref() else {
        return Ok(false);
    };
    let directions = crate::core::planning_work::task_decision_bundle(
        &root.task_decisions,
        &task.task_uid,
        &root.uid,
        root.task_intent_cycle_uid.as_deref(),
        &task.feature_uid,
        task_spec_sha256,
        &task.approved_plan_sha256,
    )?;
    Ok(roots.next().is_none()
        && directions.is_some_and(|directions| {
            directions.latest_decision_uid == authorization.direction_decision_uid
                && decision.validate().is_ok()
                && decision.task_uid == task.task_uid
                && decision.approved_plan_sha256 == task.approved_plan_sha256
                && decision.source_message_id == authorization.source_message_id
                && decision.source_context_sha256 == authorization.source_context_sha256
                && decision.created_revision == authorization.direction_revision
                && decision.created_at_unix_ms == authorization.direction_created_at_unix_ms
                && decision.authorization_receipt.subject_sha256 == authorization.direction_sha256
                && decision.authority == crate::core::lifecycle::GateActor::User
                && decision.source == crate::core::planning_work::TaskDecisionSourceV1::ExplicitImplementationDirection
                && decision.status == crate::core::planning_work::TaskDecisionStatusV1::Active
        }))
}

pub(crate) use arbitration::{CodeReviewArbitrationRequest, finish_arbitration, next_arbitration};
pub(crate) use completion::finish_repair;
pub(crate) use failure::mark_repair_failed;

pub(crate) fn next_repair(project: &mut Project) -> Option<(String, String)> {
    if project.active_turn.is_some()
        || project.activity.manager.is_some()
        || !project.active_implementations.is_empty()
    {
        return None;
    }
    completion::recover_previous_repairs(project);
    match recovery::resume_interrupted_assignment(project) {
        recovery::Resume::NotNeeded => {}
        recovery::Resume::Transient => return None,
        recovery::Resume::Handled => return None,
        recovery::Resume::Dispatch(ticket, work_id) => return Some((ticket, work_id)),
    }
    let lifecycle = LifecycleStore::new(&project.state.planning_store);
    let work_index = project
        .planning_work
        .iter()
        .enumerate()
        .filter(|(_, work)| {
            work.kind == WorkKind::CodeReviewDisposition
                && matches!(
                    work.status,
                    WorkStatus::Todo | WorkStatus::Done | WorkStatus::NeedsAttention
                )
                && work
                    .code_review_disposition
                    .as_ref()
                    .is_some_and(|disposition| {
                        disposition.status == CodeReviewDispositionStatusV1::AssignedRepair
                    })
        })
        .find(|(_, work)| {
            let Some(task_uid) = work.parent_uid.as_deref() else {
                return false;
            };
            let Some(state) = project
                .implementation_states
                .values()
                .find(|state| state.task_uid.as_deref() == Some(task_uid))
            else {
                return false;
            };
            let Ok(Some(task)) = lifecycle.task_for_planning_item(task_uid) else {
                return false;
            };
            let candidate = is_current_assignment_candidate(
                work,
                task.phase,
                task.reviewed_code_head_sha.as_deref(),
                task.reviewed_code_subject_sha256.as_deref(),
                state.verified_head.as_deref(),
            );
            candidate
                && (work.status != WorkStatus::NeedsAttention
                    || consolidated_repair_authorized(
                        &task,
                        work.code_review_disposition
                            .as_ref()
                            .map(|disposition| disposition.subject_hash.as_str())
                            .unwrap_or_default(),
                        state.verified_head.as_deref().unwrap_or_default(),
                    ))
        })
        .map(|(index, _)| index)?;
    let work = project.planning_work[work_index].clone();
    let disposition = work.code_review_disposition.clone()?;
    let task_uid = work.parent_uid.as_deref()?;
    let state = project
        .implementation_states
        .values()
        .find(|state| state.task_uid.as_deref() == Some(task_uid))?
        .clone();
    if state.manager_repair_context.is_some() {
        return None;
    }
    if state.pr_url.is_some() || state.merged_commit.is_some() {
        return mark_dispatch_attention(
            project,
            work_index,
            "The reviewed task has already been published or merged; the scoped repair cannot modify its published history.",
        );
    }
    let task = lifecycle.task_for_planning_item(task_uid).ok().flatten()?;
    let direction_is_current = match durable_repair_direction_is_current(project, &task) {
        Ok(current) => current,
        Err(_) => return None,
    };
    let consolidated_authorized = direction_is_current
        && consolidated_repair_authorized(
            &task,
            &disposition.subject_hash,
            state.verified_head.as_deref().unwrap_or_default(),
        );
    if task.repair_budget_exhausted() && !consolidated_authorized {
        return mark_dispatch_attention(
            project,
            work_index,
            "The task exhausted its bounded repair attempts. Review the recurring finding and current diff, then re-plan the task or choose an explicit follow-up decision; no further repair was dispatched.",
        );
    }
    let Some(verified_head) = state.verified_head.as_deref() else {
        return mark_dispatch_attention(
            project,
            work_index,
            "The current assigned repair has no verified head bound to its review receipt.",
        );
    };
    if !task_review_matches_repair(&task, &disposition, verified_head) {
        return mark_dispatch_attention(
            project,
            work_index,
            "The code-review disposition is stale for the current lifecycle subject; Manager must review the latest evidence.",
        );
    }
    let summary = match implementation::manager_findings_for_task(
        &project.state.planning_store.root,
        &state.ticket,
        task_uid,
    ) {
        Ok(Some(summary)) => summary,
        _ => {
            return mark_dispatch_attention(
                project,
                work_index,
                "The validated current code-review finding is unavailable; no repair was dispatched.",
            );
        }
    };
    if !receipt_matches_repair(&task, &summary, &disposition, verified_head)
        || disposition
            .receipt_binding
            .as_ref()
            .is_some_and(|binding| binding != &receipt_binding(&summary))
        || !summary.findings.iter().any(|finding| {
            finding.id == disposition.finding_id
                && disposition.finding_fingerprint.as_deref()
                    == Some(implementation::finding_fingerprint(finding).as_str())
                && finding.scope == Some(FindingScopeV1::Blocking)
        })
    {
        return mark_dispatch_attention(
            project,
            work_index,
            "The assigned blocking finding no longer matches the reviewed receipt; Manager must re-evaluate the current subject.",
        );
    }
    let current = match current_findings(project) {
        Ok(current) => current,
        Err(error) => {
            return mark_dispatch_attention(
                project,
                work_index,
                &format!(
                    "Cannot validate current code-review findings; no repair was dispatched: {error}"
                ),
            );
        }
    };
    let receipt_binding = receipt_binding(&summary);
    let Some((finding, target)) = current.iter().find(|(item, current)| {
        item.id == disposition.evidence_ref
            && current.task_uid == task_uid
            && current.finding_id == disposition.finding_id
            && current.finding_fingerprint
                == disposition
                    .finding_fingerprint
                    .as_deref()
                    .unwrap_or_default()
            && current.subject_hash == disposition.subject_hash
            && current.scope == FindingScopeV1::Blocking
            && current.receipt_binding == receipt_binding
    }) else {
        return mark_dispatch_attention(
            project,
            work_index,
            "The assigned blocking finding no longer matches the reviewed receipt; Manager must re-evaluate the current subject.",
        );
    };
    let work_id = work.uid.clone();
    let (siblings, sibling_indices) = match batching::compatible_siblings(
        project,
        work_index,
        task_uid,
        &disposition.subject_hash,
        &summary,
        consolidated_authorized,
        &current,
    ) {
        Ok(batch) => batch,
        Err(error) => {
            return mark_dispatch_attention(
                project,
                work_index,
                &format!(
                    "Cannot safely batch the assigned findings; no repair was dispatched: {error}"
                ),
            );
        }
    };
    if task.repair_budget_exhausted()
        && task
            .consolidated_repair
            .as_ref()
            .is_none_or(|authorization| {
                let mut assigned = vec![disposition.finding_id.clone()];
                assigned.extend(sibling_indices.iter().filter_map(|index| {
                    project.planning_work[*index]
                        .code_review_disposition
                        .as_ref()
                        .map(|item| item.finding_id.clone())
                }));
                assigned
                    .iter()
                    .any(|id| !authorization.blocking_finding_ids.contains(id))
            })
    {
        return mark_dispatch_attention(
            project,
            work_index,
            "The approved correction does not cover this exact assigned review batch; no repair was dispatched.",
        );
    }
    let context = ManagerRepairContextV1 {
        work_id: work_id.clone(),
        task_uid: task_uid.to_owned(),
        finding_id: disposition.finding_id,
        finding_fingerprint: disposition.finding_fingerprint,
        reviewed_subject_hash: disposition.subject_hash,
        reviewed_head_sha: summary.head_sha.clone(),
        evidence_ref: finding.id.clone(),
        manager_reason: disposition.decision_reason,
        finding_record: finding.content.clone(),
        reviewed_receipt_binding: Some(receipt_binding.clone()),
        code_review_findings: siblings,
    };
    let mut claimed_finding_ids = vec![context.finding_id.clone()];
    claimed_finding_ids.extend(
        context
            .code_review_findings
            .iter()
            .map(|finding| finding.finding_id.clone()),
    );
    if context.validate().is_err() || target.scope != FindingScopeV1::Blocking {
        return mark_dispatch_attention(
            project,
            work_index,
            "The assigned repair context failed application validation.",
        );
    }
    let ticket = state.ticket.clone();
    let mut state = state.clone();
    let original = state.clone();
    state.status = ImplementationStatus::ChangesRequested;
    state.detail = format!(
        "Manager assigned scoped repair {} for {} blocking code-review findings. The repair worker must preserve the approved specification and produce fresh verification and independent review.",
        context.work_id,
        1 + context.code_review_findings.len()
    );
    state.manager_repair_context = Some(context);
    let state_dir = match implementation::state_dir_for_task(
        &project.state.planning_store.root,
        &ticket,
        Some(task_uid),
    ) {
        Ok(path) => path,
        Err(error) => {
            return mark_dispatch_attention(
                project,
                work_index,
                &format!("Cannot locate implementation state for the repair: {error}"),
            );
        }
    };
    if let Err(error) = implementation::save(&state_dir, &state) {
        return mark_dispatch_attention(
            project,
            work_index,
            &format!("Cannot persist scoped repair assignment: {error:#}"),
        );
    }
    project.implementation_states.insert(ticket.clone(), state);
    let original_work = project.planning_work.clone();
    project.planning_work[work_index].status = WorkStatus::InProgress;
    project.planning_work[work_index]
        .code_review_disposition
        .as_mut()
        .expect("validated repair disposition")
        .receipt_binding = Some(receipt_binding.clone());
    for index in &sibling_indices {
        project.planning_work[*index].status = WorkStatus::InProgress;
        project.planning_work[*index]
            .code_review_disposition
            .as_mut()
            .expect("validated sibling repair disposition")
            .receipt_binding = Some(receipt_binding.clone());
    }
    project.planning_work[work_index].detail.push_str(
        "\n\nThe application dispatched this blocking finding to the existing task clone. Completion requires fresh verification and independent review of the changed head.",
    );
    if let Err(error) = project.save_planning_work() {
        let rollback = implementation::save(&state_dir, &original);
        project.planning_work = original_work;
        if let Err(rollback_error) = rollback {
            project.activity.pending.push(format!(
                "Could not persist the repair work status ({error}) and implementation assignment rollback failed ({rollback_error:#}); the complete repair batch remains assigned for recovery."
            ));
            mark_repair_failed(
                project,
                &ticket,
                "dispatch persistence failed and assignment rollback failed",
            );
            return None;
        }
        project
            .implementation_states
            .insert(ticket.clone(), original);
        let indices = std::iter::once(work_index)
            .chain(sibling_indices)
            .collect::<Vec<_>>();
        for index in indices {
            project.planning_work[index].status = WorkStatus::NeedsAttention;
            project.planning_work[index].detail.push_str(&format!(
                "\n\nBlocked: Could not persist the complete repair batch: {error}"
            ));
        }
        if let Err(save_error) = project.save_planning_work() {
            project.activity.pending.push(format!(
                "The complete repair batch requires attention, but that board state could not be saved: {save_error}"
            ));
        }
        return None;
    }
    if task.repair_budget_exhausted()
        && let Err(error) = LifecycleStore::new(&project.state.planning_store).apply_task_event(
            &task.task_uid,
            task.revision,
            &uuid::Uuid::new_v4().hyphenated().to_string(),
            crate::core::lifecycle::TaskEvent::ConsolidatedRepairDispatchClaimed {
                review_subject_sha256: summary.subject_hash.clone(),
                reviewed_head_sha: summary.head_sha.clone(),
                blocking_finding_ids: claimed_finding_ids,
            },
        )
    {
        let rollback = implementation::save(&state_dir, &original);
        project
            .implementation_states
            .insert(ticket.clone(), original);
        for index in std::iter::once(work_index).chain(sibling_indices.iter().copied()) {
            project.planning_work[index].status = WorkStatus::NeedsAttention;
            project.planning_work[index].detail.push_str(&format!(
                "\n\nBlocked: Could not claim the one-use repair approval: {error}"
            ));
        }
        if let Err(rollback_error) = rollback {
            project.activity.pending.push(format!(
                "Repair approval claim failed ({error}) and implementation rollback failed ({rollback_error:#})."
            ));
        }
        if let Err(save_error) = project.save_planning_work() {
            project.activity.pending.push(format!(
                "The repair batch requires attention, but its status could not be saved: {save_error}"
            ));
        }
        return None;
    }
    project.activity.pending.push(format!(
        "Manager dispatched a scoped repair for blocking code-review finding {} on task {}.",
        project.planning_work[work_index]
            .code_review_disposition
            .as_ref()
            .map(|disposition| disposition.finding_id.as_str())
            .unwrap_or("unknown"),
        task_uid
    ));
    Some((ticket, work_id))
}

#[cfg(test)]
#[path = "repair/tests.rs"]
mod tests;
