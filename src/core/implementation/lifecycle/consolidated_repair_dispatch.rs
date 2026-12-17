use super::*;

#[cfg(test)]
#[path = "consolidated_repair_dispatch_tests.rs"]
mod tests;

fn claimed_batch_work_status(status: crate::core::planning_work::WorkStatus) -> bool {
    matches!(
        status,
        crate::core::planning_work::WorkStatus::InProgress
            | crate::core::planning_work::WorkStatus::NeedsAttention
    )
}

pub(super) fn planning_identity_matches(
    planning_item_uid: &str,
    context_task_uid: &str,
    state_task_uid: Option<&str>,
) -> bool {
    context_task_uid == planning_item_uid && state_task_uid == Some(planning_item_uid)
}

fn authorization_matches_current_direction(
    authorization_uid: &str,
    policy_latest_uid: Option<&str>,
    validated_direction: Option<&crate::core::planning_work::TaskDecisionRecordV1>,
    stored_latest_direction: &crate::core::planning_work::TaskDecisionRecordV1,
) -> bool {
    let Some(validated_direction) = validated_direction else {
        return false;
    };
    policy_latest_uid == Some(authorization_uid)
        && validated_direction.decision_uid == authorization_uid
        && validated_direction.status == crate::core::planning_work::TaskDecisionStatusV1::Active
        && validated_direction.validate().is_ok()
        && stored_latest_direction.validate().is_ok()
        && stored_latest_direction.status
            == crate::core::planning_work::TaskDecisionStatusV1::Active
        && stored_latest_direction.decision_uid == authorization_uid
        && validated_direction == stored_latest_direction
}

pub(super) fn authorized(
    planning_store: &PlanningStore,
    task: &crate::core::lifecycle::TaskRecord,
    state: &Implementation,
    policy_latest_uid: Option<&str>,
    validated_direction: Option<&crate::core::planning_work::TaskDecisionRecordV1>,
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
    if !authorization.consumed
        || task.phase != crate::core::lifecycle::TaskPhase::Repairing
        || task.repair_attempts < 3
        || authorization.task_uid != task.task_uid
        || authorization.approved_plan_sha256 != task.approved_plan_sha256
        || authorization.authorized_at_revision == 0
        || authorization.review_diff_sha256
            != task.implementation_sha256.clone().unwrap_or_default()
        || authorization.review_subject_sha256
            != task
                .reviewed_code_subject_sha256
                .clone()
                .unwrap_or_default()
        || authorization.reviewed_head_sha != verified_head
        || !task.can_dispatch_consolidated_repair(
            &authorization.review_subject_sha256,
            &authorization.reviewed_head_sha,
            true,
        )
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
    let Some(review) = task.code_review.as_ref().filter(|review| {
        review.receipt_uid == authorization.review_receipt_uid
            && review.subject_sha256 == authorization.review_diff_sha256
            && review.actor == crate::core::lifecycle::GateActor::IndependentReviewer
            && review.decision == crate::core::lifecycle::GateDecision::ChangesRequested
            && task.reviewed_code_head_sha.as_deref() == Some(verified_head)
    }) else {
        return Ok(false);
    };

    let planning_work = crate::core::planning_work::load(planning_store)?;
    let mut roots = planning_work.iter().filter(|work| {
        work.parent_uid.is_none()
            && work.kind.starts_task_intent()
            && work.task_intent_uid.as_deref() == Some(work.uid.as_str())
            && work
                .task_decisions
                .iter()
                .any(|decision| decision.decision_uid == authorization.direction_decision_uid)
    });
    let Some(root) = roots.next() else {
        return Ok(false);
    };
    if roots.next().is_some() {
        return Ok(false);
    }
    let Some(direction) = root
        .task_decisions
        .iter()
        .find(|decision| decision.decision_uid == authorization.direction_decision_uid)
    else {
        return Ok(false);
    };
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

    let Some(summary) = crate::core::implementation::manager_findings_for_task(
        &planning_store.root,
        &state.ticket,
        planning_item_uid,
    )?
    else {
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
    Ok(true)
}
