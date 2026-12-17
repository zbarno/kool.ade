use super::*;

#[cfg(test)]
#[path = "recovery/tests.rs"]
mod tests;

pub(super) enum Resume {
    NotNeeded,
    Transient,
    Handled,
    Dispatch(String, String),
}

struct Preclaim {
    ticket: String,
    state: implementation::Implementation,
    context: ManagerRepairContextV1,
    task: crate::core::lifecycle::TaskRecord,
    work_index: usize,
}

fn unclaimed_exhausted_repair(
    phase: crate::core::lifecycle::TaskPhase,
    repair_attempts: u8,
    authorization_consumed: bool,
    runtime_qa: bool,
) -> bool {
    phase == crate::core::lifecycle::TaskPhase::Repairing
        && repair_attempts >= 3
        && !authorization_consumed
        && !runtime_qa
}

pub(super) fn resume_interrupted_assignment(project: &mut Project) -> Resume {
    let candidate = match unclaimed_exhausted_preclaim(project) {
        Ok(Some(candidate)) => candidate,
        Ok(None) => return Resume::NotNeeded,
        Err(_) => return Resume::Transient,
    };
    let Preclaim {
        ticket,
        state,
        context,
        task,
        work_index,
    } = candidate;
    let planning_item_uid = context.task_uid.as_str();
    let Some(verified_head) = state.verified_head.as_deref() else {
        fail_interrupted_assignment(
            project,
            &ticket,
            &state,
            &context,
            "The interrupted repair has no verified reviewed head.",
        );
        return Resume::Handled;
    };
    let disposition = project.planning_work[work_index]
        .code_review_disposition
        .as_ref();
    let direction_is_current = match super::durable_repair_direction_is_current(project, &task) {
        Ok(current) => current,
        Err(_) => return Resume::Transient,
    };
    let valid_authorization = disposition.is_some_and(|disposition| {
        direction_is_current
            && consolidated_repair_authorized(&task, &disposition.subject_hash, verified_head)
    });
    if !valid_authorization
        || task.planning_item_uid.as_deref() != Some(planning_item_uid)
        || state.task_uid.as_deref() != Some(planning_item_uid)
        || context.validate().is_err()
        || context.reviewed_head_sha != verified_head
    {
        fail_interrupted_assignment(
            project,
            &ticket,
            &state,
            &context,
            "The saved repair assignment no longer has a current, unconsumed user authorization.",
        );
        return Resume::Handled;
    }
    let summary = match implementation::manager_findings_for_task(
        &project.state.planning_store.root,
        &ticket,
        planning_item_uid,
    ) {
        Ok(Some(summary)) => summary,
        Ok(None) | Err(_) => return Resume::Transient,
    };
    let binding = receipt_binding(&summary);
    if !context_matches_current_assignment(
        project,
        &task,
        &context,
        &summary,
        &binding,
        verified_head,
    ) {
        fail_interrupted_assignment(
            project,
            &ticket,
            &state,
            &context,
            "The saved repair assignment no longer matches the exact current review batch.",
        );
        return Resume::Handled;
    }

    let mut assignment_ids = vec![context.finding_id.clone()];
    assignment_ids.extend(
        context
            .code_review_findings
            .iter()
            .map(|finding| finding.finding_id.clone()),
    );
    let mut assignment_work_ids = vec![context.work_id.clone()];
    assignment_work_ids.extend(
        context
            .code_review_findings
            .iter()
            .map(|finding| finding.work_id.clone()),
    );
    let previous_work = project.planning_work.clone();
    for work in &mut project.planning_work {
        if assignment_work_ids.contains(&work.uid) {
            work.status = WorkStatus::InProgress;
            if let Some(disposition) = work.code_review_disposition.as_mut() {
                disposition.receipt_binding = Some(binding.clone());
            }
        }
    }
    if let Err(error) = project.save_planning_work() {
        project.planning_work = previous_work;
        project.activity.pending.push(format!(
            "Interrupted repair assignment could not be persisted and will be retried: {error}"
        ));
        return Resume::Transient;
    }
    if let Err(error) = LifecycleStore::new(&project.state.planning_store).apply_task_event(
        &task.task_uid,
        task.revision,
        &uuid::Uuid::new_v4().hyphenated().to_string(),
        crate::core::lifecycle::TaskEvent::ConsolidatedRepairDispatchClaimed {
            review_subject_sha256: summary.subject_hash,
            reviewed_head_sha: summary.head_sha,
            blocking_finding_ids: assignment_ids,
        },
    ) {
        fail_interrupted_assignment(
            project,
            &ticket,
            &state,
            &context,
            &format!("Could not claim the interrupted one-use repair authorization: {error}"),
        );
        return Resume::Handled;
    }
    Resume::Dispatch(ticket, context.work_id)
}

fn unclaimed_exhausted_preclaim(project: &Project) -> anyhow::Result<Option<Preclaim>> {
    let lifecycle = LifecycleStore::new(&project.state.planning_store);
    for (ticket, state) in &project.implementation_states {
        let Some(context) = state
            .manager_repair_context
            .as_ref()
            .filter(|context| !context.is_runtime_qa())
        else {
            continue;
        };
        let Some(work_index) = project.planning_work.iter().position(|work| {
            work.uid == context.work_id
                && work.parent_uid.as_deref() == Some(context.task_uid.as_str())
                && work.kind == WorkKind::CodeReviewDisposition
                && matches!(
                    work.status,
                    WorkStatus::Todo
                        | WorkStatus::Done
                        | WorkStatus::NeedsAttention
                        | WorkStatus::InProgress
                )
                && work
                    .code_review_disposition
                    .as_ref()
                    .is_some_and(|disposition| {
                        disposition.status == CodeReviewDispositionStatusV1::AssignedRepair
                            && disposition.finding_id == context.finding_id
                            && disposition.subject_hash == context.reviewed_subject_hash
                    })
        }) else {
            continue;
        };
        let Some(task) = lifecycle.task_for_planning_item(&context.task_uid)? else {
            continue;
        };
        let Some(authorization) = task.consolidated_repair.as_ref() else {
            continue;
        };
        if !unclaimed_exhausted_repair(
            task.phase,
            task.repair_attempts,
            authorization.consumed,
            context.is_runtime_qa(),
        ) || context.validate().is_err()
            || context.task_uid != state.task_uid.as_deref().unwrap_or_default()
            || context.reviewed_subject_hash != authorization.review_subject_sha256
            || context.reviewed_head_sha != authorization.reviewed_head_sha
            || state.verified_head.as_deref() != Some(context.reviewed_head_sha.as_str())
        {
            continue;
        }
        return Ok(Some(Preclaim {
            ticket: ticket.clone(),
            state: state.clone(),
            context: context.clone(),
            task,
            work_index,
        }));
    }
    Ok(None)
}

fn context_matches_current_assignment(
    project: &Project,
    task: &crate::core::lifecycle::TaskRecord,
    context: &ManagerRepairContextV1,
    summary: &implementation::ManagerCodeReviewFindings,
    binding: &str,
    verified_head: &str,
) -> bool {
    let Some(disposition) = project.planning_work.iter().find_map(|work| {
        (work.uid == context.work_id)
            .then_some(work.code_review_disposition.as_ref())
            .flatten()
    }) else {
        return false;
    };
    if !task_review_matches_repair(task, disposition, verified_head)
        || !receipt_matches_repair(task, summary, disposition, verified_head)
        || context.reviewed_subject_hash != summary.subject_hash
        || context.reviewed_head_sha != summary.head_sha
        || context.reviewed_receipt_binding.as_deref() != Some(binding)
        || disposition.finding_id != context.finding_id
        || disposition.finding_fingerprint != context.finding_fingerprint
        || disposition.evidence_ref != context.evidence_ref
        || disposition.scope != Some(FindingScopeV1::Blocking)
    {
        return false;
    }
    let mut expected = vec![(
        context.work_id.as_str(),
        context.finding_id.as_str(),
        context.finding_fingerprint.as_deref(),
        context.evidence_ref.as_str(),
    )];
    expected.extend(context.code_review_findings.iter().map(|finding| {
        (
            finding.work_id.as_str(),
            finding.finding_id.as_str(),
            Some(finding.finding_fingerprint.as_str()),
            finding.evidence_ref.as_str(),
        )
    }));
    let current_assigned = project
        .planning_work
        .iter()
        .filter(|work| {
            work.kind == WorkKind::CodeReviewDisposition
                && work.parent_uid.as_deref() == Some(context.task_uid.as_str())
                && work
                    .code_review_disposition
                    .as_ref()
                    .is_some_and(|disposition| {
                        disposition.status == CodeReviewDispositionStatusV1::AssignedRepair
                            && disposition.subject_hash == context.reviewed_subject_hash
                            && disposition.scope == Some(FindingScopeV1::Blocking)
                            && matches!(
                                work.status,
                                WorkStatus::Todo
                                    | WorkStatus::Done
                                    | WorkStatus::NeedsAttention
                                    | WorkStatus::InProgress
                            )
                    })
        })
        .collect::<Vec<_>>();
    if current_assigned.len() != expected.len() {
        return false;
    }
    expected
        .into_iter()
        .all(|(work_id, finding_id, fingerprint, evidence_ref)| {
            let Some(work) = current_assigned.iter().find(|work| work.uid == work_id) else {
                return false;
            };
            let Some(disposition) = work.code_review_disposition.as_ref() else {
                return false;
            };
            disposition.finding_id == finding_id
                && disposition.owner_work_id == work_id
                && disposition.finding_fingerprint.as_deref() == fingerprint
                && disposition.evidence_ref == evidence_ref
                && disposition
                    .receipt_binding
                    .as_deref()
                    .is_none_or(|value| value == binding)
                && summary.findings.iter().any(|finding| {
                    finding.id == finding_id
                        && finding.scope == Some(FindingScopeV1::Blocking)
                        && implementation::finding_fingerprint(finding)
                            == fingerprint.unwrap_or_default()
                })
                && task
                    .consolidated_repair
                    .as_ref()
                    .is_some_and(|authorization| {
                        authorization
                            .blocking_finding_ids
                            .iter()
                            .any(|approved| approved == finding_id)
                    })
        })
}

fn fail_interrupted_assignment(
    project: &mut Project,
    ticket: &str,
    state: &implementation::Implementation,
    context: &ManagerRepairContextV1,
    reason: &str,
) {
    let detail = format!("Blocked: {reason}");
    for work in &mut project.planning_work {
        if work.uid == context.work_id
            || context
                .code_review_findings
                .iter()
                .any(|finding| finding.work_id == work.uid)
        {
            work.status = WorkStatus::NeedsAttention;
            if !work.detail.contains(&detail) {
                work.detail.push_str(&format!("\n\n{detail}"));
            }
        }
    }
    if let Err(error) = project.save_planning_work() {
        project.activity.pending.push(format!(
            "Interrupted code-review repair requires attention, but its assignment state could not be saved: {error}"
        ));
    }
    clear_orphaned_context(project, ticket, state, reason);
}

fn clear_orphaned_context(
    project: &mut Project,
    ticket: &str,
    state: &implementation::Implementation,
    reason: &str,
) {
    let mut state = state.clone();
    state.manager_repair_context = None;
    state.status = ImplementationStatus::Blocked;
    state.detail = reason.to_owned();
    if let Ok(path) = implementation::state_dir_for_task(
        &project.state.planning_store.root,
        ticket,
        state.task_uid.as_deref(),
    ) && let Err(error) = implementation::save(&path, &state)
    {
        project.activity.pending.push(format!(
            "Interrupted repair context could not be cleared from implementation state: {error:#}"
        ));
    }
    project
        .implementation_states
        .insert(ticket.to_owned(), state);
}
