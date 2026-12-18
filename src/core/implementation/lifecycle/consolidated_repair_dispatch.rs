use super::*;
mod direction;
mod recovery;
use direction::{
    authorization_matches_current_direction, claimed_batch_work_status, planning_identity_matches,
};
pub(super) use recovery::saved_candidate_authorized;
use recovery::{recovered_review_state_matches, rejected_review_matches};

#[cfg(test)]
#[path = "consolidated_repair_dispatch_tests.rs"]
mod tests;

pub(super) fn authorized(
    planning_store: &PlanningStore,
    task: &crate::core::lifecycle::TaskRecord,
    state: &Implementation,
    policy_latest_uid: Option<&str>,
    validated_direction: Option<&crate::core::planning_work::TaskDecisionRecordV1>,
) -> anyhow::Result<bool> {
    authorized_inner(
        planning_store,
        task,
        state,
        policy_latest_uid,
        validated_direction,
        false,
    )
}

fn authorized_inner(
    planning_store: &PlanningStore,
    task: &crate::core::lifecycle::TaskRecord,
    state: &Implementation,
    policy_latest_uid: Option<&str>,
    validated_direction: Option<&crate::core::planning_work::TaskDecisionRecordV1>,
    saved_candidate: bool,
) -> anyhow::Result<bool> {
    let Some(authorization) = task.consolidated_repair.as_ref() else {
        return Ok(false);
    };
    let Some(context) = state.manager_repair_context.as_ref() else {
        return Ok(false);
    };
    let Some(planning_item_uid) = task.planning_item_uid.as_deref() else {
        return Ok(false);
    };
    let Some(verified_head) = state.verified_head.as_deref() else {
        return Ok(false);
    };
    let reviewed_head = if saved_candidate {
        authorization.reviewed_head_sha.as_str()
    } else {
        verified_head
    };
    let historical_rejection = task
        .review_history
        .iter()
        .find(|review| rejected_review_matches(review, authorization));
    let active_review = !saved_candidate
        && task.phase == crate::core::lifecycle::TaskPhase::Repairing
        && task.can_dispatch_consolidated_repair(
            &authorization.review_subject_sha256,
            &authorization.reviewed_head_sha,
            true,
        );
    let recovered_review = saved_candidate && recovered_review_state_matches(task, authorization);
    if !authorization.consumed
        || !(active_review || recovered_review)
        || task.repair_attempts < 3
        || (saved_candidate && verified_head == authorization.reviewed_head_sha)
        || authorization.task_uid != task.task_uid
        || authorization.approved_plan_sha256 != task.approved_plan_sha256
        || authorization.authorized_at_revision == 0
        || authorization.review_diff_sha256
            != task.implementation_sha256.clone().unwrap_or_default()
        || (active_review
            && (authorization.review_subject_sha256
                != task
                    .reviewed_code_subject_sha256
                    .clone()
                    .unwrap_or_default()
                || authorization.reviewed_head_sha != verified_head))
        || authorization.reviewed_head_sha != reviewed_head
        || context.validate().is_err()
        || context.is_runtime_qa()
        || !planning_identity_matches(
            planning_item_uid,
            &context.task_uid,
            state.task_uid.as_deref(),
        )
        || context.reviewed_subject_hash != authorization.review_subject_sha256
        || context.reviewed_head_sha != authorization.reviewed_head_sha
    {
        return Ok(false);
    }
    let review = if active_review {
        task.code_review.as_ref().filter(|review| {
            review.receipt_uid == authorization.review_receipt_uid
                && review.subject_sha256 == authorization.review_diff_sha256
                && review.actor == crate::core::lifecycle::GateActor::IndependentReviewer
                && review.decision == crate::core::lifecycle::GateDecision::ChangesRequested
                && task.reviewed_code_head_sha.as_deref() == Some(verified_head)
        })
    } else {
        historical_rejection
    };
    let Some(review) = review else {
        return Ok(false);
    };

    let planning_work = crate::core::planning_work::load(planning_store)?;
    let Some((root, direction)) = direction::unique_owner_for_decision(
        &planning_work,
        &task.task_uid,
        &task.feature_uid,
        &authorization.direction_decision_uid,
    ) else {
        return Ok(false);
    };
    if !direction::workflow_task_intent_matches(planning_store, task, &root.uid)?
        || !direction::corrective_prior_decision_matches(&planning_work, task, root, authorization)
    {
        return Ok(false);
    }
    let Some(task_spec_sha256) = task.task_spec_sha256.as_deref() else {
        return Ok(false);
    };
    let Some(directions) = crate::core::planning_work::task_decision_bundle(
        &root.task_decisions,
        &task.task_uid,
        &root.uid,
        root.task_intent_cycle_uid.as_deref(),
        &task.feature_uid,
        task_spec_sha256,
        &task.approved_plan_sha256,
    )?
    else {
        return Ok(false);
    };
    let active_directions = root
        .task_decisions
        .iter()
        .filter(|candidate| {
            candidate.task_uid == task.task_uid
                && candidate.status == crate::core::planning_work::TaskDecisionStatusV1::Active
        })
        .collect::<Vec<_>>();
    if active_directions
        .iter()
        .enumerate()
        .any(|(index, candidate)| {
            active_directions[..index]
                .iter()
                .any(|prior| prior.created_revision == candidate.created_revision)
        })
    {
        return Ok(false);
    }
    if direction.validate().is_err()
        || !authorization_matches_current_direction(
            &authorization.direction_decision_uid,
            policy_latest_uid,
            validated_direction,
            direction,
        )
        || directions.latest_decision_uid != authorization.direction_decision_uid
        || direction.task_uid != task.task_uid
        || direction.approved_plan_sha256 != task.approved_plan_sha256
        || direction.source_message_id != authorization.source_message_id
        || direction.source_context_sha256 != authorization.source_context_sha256
        || direction.created_revision != authorization.direction_revision
        || direction.created_at_unix_ms != authorization.direction_created_at_unix_ms
        || direction.authorization_receipt.subject_sha256 != authorization.direction_sha256
        || direction.authority != crate::core::lifecycle::GateActor::User
        || direction.source
            != crate::core::planning_work::TaskDecisionSourceV1::ExplicitImplementationDirection
        || direction.status != crate::core::planning_work::TaskDecisionStatusV1::Active
        || direction.created_at_unix_ms <= review.recorded_at_unix_ms
    {
        return Ok(false);
    }
    if let Some(anchor) = authorization.corrective_plan.as_ref() {
        let Some(plan) = task.corrective_plan.as_ref() else {
            return Ok(false);
        };
        let items = crate::core::lifecycle::CorrectivePlanItemV1::parse_direction(
            &direction.decision_uid,
            &direction.text,
        );
        if items.as_ref().ok() != Some(&plan.items)
            || plan.decision_uid != direction.decision_uid
            || plan.source_message_id != direction.source_message_id
            || plan.source_context_sha256 != direction.source_context_sha256
            || plan.direction_sha256 != direction.authorization_receipt.subject_sha256
            || anchor.task_spec_sha256 != plan.task_spec_sha256
        {
            return Ok(false);
        }
    } else if task.corrective_plan.is_some() {
        return Ok(false);
    }

    let summary = if saved_candidate && authorization.corrective_plan.is_some() {
        historical_rejection
            .map(|review| {
                crate::core::implementation::manager_findings_for_interrupted_repair(
                    &planning_store.root,
                    &state.ticket,
                    planning_item_uid,
                    review,
                    &authorization.reviewed_head_sha,
                    &authorization.review_subject_sha256,
                    &authorization.review_diff_sha256,
                )
            })
            .transpose()?
            .flatten()
    } else {
        crate::core::implementation::manager_findings_for_task(
            &planning_store.root,
            &state.ticket,
            planning_item_uid,
        )?
    };
    let Some(summary) = summary else {
        return Ok(false);
    };
    let receipt_binding = crate::core::implementation::receipt_binding(&summary);
    let mut assignments = vec![(
        context.work_id.as_str(),
        context.finding_id.as_str(),
        context.finding_fingerprint.as_deref(),
        context.evidence_ref.as_str(),
    )];
    assignments.extend(context.code_review_findings.iter().map(|finding| {
        (
            finding.work_id.as_str(),
            finding.finding_id.as_str(),
            Some(finding.finding_fingerprint.as_str()),
            finding.evidence_ref.as_str(),
        )
    }));
    let assignment_ids = assignments
        .iter()
        .map(|(_, finding_id, _, _)| *finding_id)
        .collect::<std::collections::HashSet<_>>();
    let assignment_work_ids = assignments
        .iter()
        .map(|(work_id, _, _, _)| *work_id)
        .collect::<std::collections::HashSet<_>>();
    let authorized_blockers = authorization
        .blocking_finding_ids
        .iter()
        .map(String::as_str)
        .collect::<std::collections::HashSet<_>>();
    let current_work = planning_work
        .iter()
        .filter(|work| {
            work.kind == crate::core::planning_work::WorkKind::CodeReviewDisposition
                && work.parent_uid.as_deref() == Some(planning_item_uid)
                && claimed_batch_work_status(work.status)
                && work
                    .code_review_disposition
                    .as_ref()
                    .is_some_and(|disposition| {
                        disposition.status
                        == crate::core::planning_work::CodeReviewDispositionStatusV1::AssignedRepair
                        && disposition.subject_hash == context.reviewed_subject_hash
                        && disposition.receipt_binding.as_deref() == Some(receipt_binding.as_str())
                    })
        })
        .collect::<Vec<_>>();
    if summary.pass
        || summary.task_uid != planning_item_uid
        || summary.subject_hash != authorization.review_subject_sha256
        || summary.diff_hash != authorization.review_diff_sha256
        || summary.head_sha != authorization.reviewed_head_sha
        || receipt_binding
            != context
                .reviewed_receipt_binding
                .as_deref()
                .unwrap_or_default()
        || assignment_ids.len() != assignments.len()
        || assignment_work_ids.len() != assignments.len()
        || authorized_blockers.len() != authorization.blocking_finding_ids.len()
        || authorized_blockers != assignment_ids
        || current_work.len() != assignments.len()
    {
        return Ok(false);
    }
    for (work_id, finding_id, fingerprint, evidence_ref) in assignments {
        if !authorization
            .blocking_finding_ids
            .iter()
            .any(|approved| approved == finding_id)
        {
            return Ok(false);
        }
        let Some(work) = current_work.iter().find(|work| work.uid == work_id) else {
            return Ok(false);
        };
        let Some(disposition) = work.code_review_disposition.as_ref() else {
            return Ok(false);
        };
        if disposition.finding_id != finding_id
            || disposition.finding_fingerprint.as_deref() != fingerprint
            || disposition.owner_work_id != work.uid
            || disposition.evidence_ref != evidence_ref
            || disposition.scope != Some(crate::harness::prompt_catalog::FindingScopeV1::Blocking)
            || !summary.findings.iter().any(|finding| {
                finding.id == finding_id
                    && finding.scope
                        == Some(crate::harness::prompt_catalog::FindingScopeV1::Blocking)
                    && crate::core::implementation::finding_fingerprint(finding)
                        == fingerprint.unwrap_or_default()
            })
        {
            return Ok(false);
        }
    }
    if task
        .corrective_plan
        .as_ref()
        .is_some_and(|plan| plan.failed_checklist.is_some())
        && crate::core::lifecycle::validate_consumed_retry_context(
            planning_store,
            task,
            context,
            &summary,
            &planning_work,
        )
        .is_err()
    {
        return Ok(false);
    }
    Ok(true)
}
