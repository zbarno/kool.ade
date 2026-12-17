use super::*;
#[path = "completion/identity.rs"]
mod identity;
#[path = "completion/recovery.rs"]
mod recovery;
#[path = "completion/runtime_qa.rs"]
mod runtime_qa;
#[cfg(test)]
#[path = "completion/tests.rs"]
mod tests;

use identity::{repair_finding_identity_resolved, review_matches_new_head};
pub(super) use recovery::recover_previous_repairs;
use recovery::{completion_outcomes_already_applied, mark_attention};

pub(crate) fn finish_repair(project: &mut Project, ticket: &str) {
    let Some(mut state) = project.implementation_states.get(ticket).cloned() else {
        return;
    };
    let Some(context) = state.manager_repair_context.clone() else {
        return;
    };
    if context.is_runtime_qa() {
        runtime_qa::finish(project, ticket, &context);
        return;
    }
    let review = implementation::manager_findings_for_task(
        &project.state.planning_store.root,
        ticket,
        &context.task_uid,
    );
    let review = match review {
        Ok(Some(review)) => review,
        Ok(None) => {
            mark_attention(
                project,
                &context,
                "The worker completed without a validated independent review receipt for its current head.",
            );
            return;
        }
        Err(error) => {
            mark_attention(
                project,
                &context,
                &format!("The current independent review receipt is invalid: {error:#}"),
            );
            return;
        }
    };
    let lifecycle = LifecycleStore::new(&project.state.planning_store);
    let current_task = lifecycle
        .task_for_planning_item(&context.task_uid)
        .ok()
        .flatten();
    let review_is_current = current_task.as_ref().is_some_and(|task| {
        review_matches_new_head(
            &context,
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
    });
    if !review_is_current {
        mark_attention(
            project,
            &context,
            "The review receipt does not prove independent review of a new current head and subject; the repair remains unresolved.",
        );
        return;
    };
    let current_receipt_binding =
        crate::app::manager::catalog::code_reviews::receipt_binding(&review);
    if completion_outcomes_already_applied(
        &project.planning_work,
        &context,
        &review,
        &current_receipt_binding,
    ) {
        state.manager_repair_context = None;
        state.detail.push_str(
            "\nRecovered completion of the Manager-assigned code-review repair from its already persisted fresh-review outcomes.",
        );
        let state_dir = match implementation::state_dir_for_task(
            &project.state.planning_store.root,
            ticket,
            Some(&context.task_uid),
        ) {
            Ok(path) => path,
            Err(error) => {
                project.activity.pending.push(format!(
                    "Cannot finish recovering the completed code-review repair because its implementation record cannot be located: {error}"
                ));
                return;
            }
        };
        if let Err(error) = implementation::save(&state_dir, &state) {
            project.activity.pending.push(format!(
                "Cannot clear the recovered code-review repair context; its persisted outcomes remain available for retry: {error:#}"
            ));
            return;
        }
        project
            .implementation_states
            .insert(ticket.to_owned(), state);
        return;
    }
    let mut assignments = vec![(
        context.work_id.clone(),
        context.finding_id.clone(),
        context.finding_fingerprint.clone(),
        context.evidence_ref.clone(),
    )];
    assignments.extend(context.code_review_findings.iter().map(|finding| {
        (
            finding.work_id.clone(),
            finding.finding_id.clone(),
            Some(finding.finding_fingerprint.clone()),
            finding.evidence_ref.clone(),
        )
    }));
    let records_match =
        assignments
            .iter()
            .all(|(work_id, finding_id, fingerprint, evidence_ref)| {
                project.planning_work.iter().any(|work| {
                    work.uid == *work_id
                        && work.kind == WorkKind::CodeReviewDisposition
                        && work.code_review_disposition.as_ref().is_some_and(|d| {
                            d.status == CodeReviewDispositionStatusV1::AssignedRepair
                                && d.finding_id == *finding_id
                                && d.subject_hash == context.reviewed_subject_hash
                                && d.owner_work_id == *work_id
                                && d.finding_fingerprint == *fingerprint
                                && d.receipt_binding == context.reviewed_receipt_binding
                                && d.evidence_ref == *evidence_ref
                                && d.scope
                                    == Some(
                                        crate::harness::prompt_catalog::FindingScopeV1::Blocking,
                                    )
                                && work.parent_uid.as_deref() == Some(context.task_uid.as_str())
                        })
                })
            });
    if !records_match {
        mark_attention(
            project,
            &context,
            "An assigned sibling repair record is missing or changed.",
        );
        return;
    }
    let original_work = project.planning_work.clone();
    let mut updated_indices = Vec::new();
    for (work_id, finding_id, fingerprint, evidence_ref) in &assignments {
        let Some(index) = project.planning_work.iter().position(|work| {
            work.uid == *work_id
                && work.kind == WorkKind::CodeReviewDisposition
                && work.code_review_disposition.as_ref().is_some_and(|d| {
                    d.status == CodeReviewDispositionStatusV1::AssignedRepair
                        && d.finding_id == *finding_id
                        && d.subject_hash == context.reviewed_subject_hash
                        && d.owner_work_id == *work_id
                        && d.finding_fingerprint == *fingerprint
                        && d.receipt_binding == context.reviewed_receipt_binding
                        && d.evidence_ref == *evidence_ref
                        && d.scope == Some(crate::harness::prompt_catalog::FindingScopeV1::Blocking)
                        && work.parent_uid.as_deref() == Some(context.task_uid.as_str())
                })
        }) else {
            unreachable!("assigned work records were validated above")
        };
        let resolved =
            repair_finding_identity_resolved(finding_id, fingerprint.as_deref(), &review);
        let Some(disposition) = project.planning_work[index]
            .code_review_disposition
            .as_mut()
        else {
            return;
        };
        disposition.status = if resolved {
            CodeReviewDispositionStatusV1::Resolved
        } else {
            CodeReviewDispositionStatusV1::Open
        };
        disposition.receipt_binding = Some(current_receipt_binding.clone());
        project.planning_work[index].status = if resolved {
            WorkStatus::Done
        } else {
            WorkStatus::NeedsAttention
        };
        project.planning_work[index].detail.push_str(&format!(
            "\n\n{} by independent review on head {}. {}",
            if resolved { "Resolved" } else { "Not resolved" }, review.head_sha,
            if resolved { "The assigned finding is absent from the fresh receipt." } else { "Manager must re-evaluate the current receipt; another repair is not dispatched automatically." }
        ));
        updated_indices.push(index);
    }
    let resolved = updated_indices
        .iter()
        .all(|index| project.planning_work[*index].status == WorkStatus::Done);
    if let Err(error) = project.save_planning_work() {
        for index in updated_indices {
            project.planning_work[index] = original_work[index].clone();
        }
        project.activity.pending.push(format!(
            "Fresh code review completed, but the repair disposition could not be updated: {error}"
        ));
        return;
    }
    let persisted_work = project.planning_work.clone();
    state.manager_repair_context = None;
    state.detail.push_str(if resolved {
        "\nThe Manager-assigned code-review repair was resolved by a fresh passing review."
    } else {
        "\nThe Manager-assigned code-review repair needs renewed Manager triage after fresh review."
    });
    let state_dir = match implementation::state_dir_for_task(
        &project.state.planning_store.root,
        ticket,
        Some(&context.task_uid),
    ) {
        Ok(path) => path,
        Err(error) => {
            for index in updated_indices {
                restore_completion_work(&mut project.planning_work[index], &original_work[index]);
            }
            if let Err(rollback_error) = project.save_planning_work() {
                project.planning_work = persisted_work;
                project.activity.pending.push(format!(
                    "Repair board rollback also failed ({rollback_error}); the saved board remains recoverable with the prior repair context."
                ));
            }
            project.activity.pending.push(format!(
                "Cannot finalize code-review repair state because its implementation record cannot be located: {error}"
            ));
            return;
        }
    };
    if let Err(error) = implementation::save(&state_dir, &state) {
        for index in updated_indices {
            restore_completion_work(&mut project.planning_work[index], &original_work[index]);
        }
        if let Err(rollback_error) = project.save_planning_work() {
            project.planning_work = persisted_work;
            project.activity.pending.push(format!(
                "Repair board rollback also failed ({rollback_error}); the saved board remains recoverable with the prior repair context."
            ));
        }
        project.activity.pending.push(format!(
            "Cannot finalize code-review repair state; the assignment was retained for recovery: {error:#}"
        ));
        return;
    }
    project
        .implementation_states
        .insert(ticket.to_owned(), state);
    project.activity.pending.push(if resolved {
        format!("Independent review resolved the assigned code-review finding for task {ticket}.")
    } else {
        format!("The assigned code-review repair remains unresolved for task {ticket}; Manager triage is required.")
    });
}

fn restore_completion_work(current: &mut Work, original: &Work) {
    current.status = original.status;
    current.detail = original.detail.clone();
    current.code_review_disposition = original.code_review_disposition.clone();
}
