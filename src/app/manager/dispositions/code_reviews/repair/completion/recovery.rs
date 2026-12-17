use super::*;

pub(in super::super) fn recover_previous_repairs(project: &mut Project) {
    let recoverable = project
        .implementation_states
        .iter()
        .filter_map(|(ticket, state)| {
            let context = state.manager_repair_context.as_ref()?;
            (!context.is_runtime_qa() && has_authoritative_new_receipt(project, ticket, context))
                .then_some(ticket.clone())
        })
        .collect::<Vec<_>>();
    for ticket in recoverable {
        finish_repair(project, &ticket);
    }
}

fn has_authoritative_new_receipt(
    project: &Project,
    ticket: &str,
    context: &ManagerRepairContextV1,
) -> bool {
    let Ok(Some(review)) = implementation::manager_findings_for_task(
        &project.state.planning_store.root,
        ticket,
        &context.task_uid,
    ) else {
        return false;
    };
    let lifecycle = LifecycleStore::new(&project.state.planning_store);
    let Ok(Some(task)) = lifecycle.task_for_planning_item(&context.task_uid) else {
        return false;
    };
    review_matches_new_head(
        context,
        &review.head_sha,
        &review.subject_hash,
        task.reviewed_code_head_sha.as_deref(),
        task.reviewed_code_subject_sha256.as_deref(),
    ) && task.code_review.as_ref().is_some_and(|gate| {
        gate.subject_sha256 == review.diff_hash
            && gate.subject_uid == task.task_uid
            && gate.decision
                == if review.pass {
                    crate::core::lifecycle::GateDecision::Approved
                } else {
                    crate::core::lifecycle::GateDecision::ChangesRequested
                }
            && gate.reviewer_run_id.as_deref() == Some(review.reviewer_run_id.as_str())
            && gate.reviewer_session_id.as_deref() == Some(review.reviewer_session_id.as_str())
            && gate.author_run_id.as_deref() == Some(review.author_run_id.as_str())
            && gate.author_session_id.as_deref() == Some(review.author_session_id.as_str())
            && gate.actor == crate::core::lifecycle::GateActor::IndependentReviewer
    }) && task.planning_item_uid.as_deref() == Some(review.task_uid.as_str())
        && task.implementation_sha256.as_deref() == Some(review.diff_hash.as_str())
}

pub(super) fn completion_outcomes_already_applied(
    work: &[Work],
    context: &ManagerRepairContextV1,
    review: &implementation::ManagerCodeReviewFindings,
    receipt_binding: &str,
) -> bool {
    let assignments = std::iter::once((
        context.work_id.as_str(),
        context.finding_id.as_str(),
        context.finding_fingerprint.as_deref(),
        context.evidence_ref.as_str(),
    ))
    .chain(context.code_review_findings.iter().map(|finding| {
        (
            finding.work_id.as_str(),
            finding.finding_id.as_str(),
            Some(finding.finding_fingerprint.as_str()),
            finding.evidence_ref.as_str(),
        )
    }));
    assignments
        .into_iter()
        .all(|(work_id, finding_id, fingerprint, evidence_ref)| {
            let resolved = repair_finding_identity_resolved(finding_id, fingerprint, review);
            let expected_disposition_status = if resolved {
                CodeReviewDispositionStatusV1::Resolved
            } else {
                CodeReviewDispositionStatusV1::Open
            };
            let expected_work_status = if resolved {
                WorkStatus::Done
            } else {
                WorkStatus::NeedsAttention
            };
            work.iter().any(|item| {
                item.uid == work_id
                    && item.kind == WorkKind::CodeReviewDisposition
                    && item.parent_uid.as_deref() == Some(context.task_uid.as_str())
                    && item.status == expected_work_status
                    && item
                        .code_review_disposition
                        .as_ref()
                        .is_some_and(|disposition| {
                            disposition.status == expected_disposition_status
                                && disposition.finding_id == finding_id
                                && disposition.subject_hash == context.reviewed_subject_hash
                                && disposition.owner_work_id == work_id
                                && disposition.finding_fingerprint.as_deref() == fingerprint
                                && disposition.evidence_ref == evidence_ref
                                && disposition.scope
                                    == Some(
                                        crate::harness::prompt_catalog::FindingScopeV1::Blocking,
                                    )
                                && disposition.receipt_binding.as_deref() == Some(receipt_binding)
                        })
            })
        })
}

pub(super) fn mark_attention(
    project: &mut Project,
    context: &ManagerRepairContextV1,
    reason: &str,
) {
    let work_ids = std::iter::once(context.work_id.as_str())
        .chain(
            context
                .code_review_findings
                .iter()
                .map(|finding| finding.work_id.as_str()),
        )
        .collect::<Vec<_>>();
    let indices = project
        .planning_work
        .iter()
        .enumerate()
        .filter_map(|(index, work)| {
            (work_ids.contains(&work.uid.as_str())
                && work.kind == WorkKind::CodeReviewDisposition
                && work.code_review_disposition.as_ref().is_some())
            .then_some(index)
        })
        .collect::<Vec<_>>();
    if indices.is_empty() {
        project.activity.pending.push(format!(
            "Code-review repair {} requires attention, but its board record is missing: {reason}",
            context.work_id
        ));
        return;
    }
    let previous = indices
        .iter()
        .map(|index| (*index, project.planning_work[*index].clone()))
        .collect::<Vec<_>>();
    for index in &indices {
        project.planning_work[*index].status = WorkStatus::NeedsAttention;
        project.planning_work[*index]
            .detail
            .push_str(&format!("\n\nRepair stopped: {reason}"));
    }
    if let Err(error) = project.save_planning_work() {
        for (index, work) in previous {
            project.planning_work[index] = work;
        }
        project.activity.pending.push(format!(
            "Code-review repair {} requires attention, but its board state could not be saved: {error}",
            context.work_id
        ));
    }
}
