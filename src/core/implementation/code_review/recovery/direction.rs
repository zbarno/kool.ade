use super::*;

/// A newer, validated user direction authorizes a fresh author correction after
/// a no-finding ReviewUnable. It never authorizes reviewer retry or gate bypass.
pub(in crate::core::implementation) fn has_fresh_explicit_direction(
    planning_store: &crate::artifacts::planning_store::PlanningStore,
    dir: &Path,
    state: &Implementation,
    task: &crate::core::lifecycle::TaskRecord,
    latest_decision_uid: Option<&str>,
) -> anyhow::Result<bool> {
    let Some(latest_decision_uid) = latest_decision_uid else {
        return Ok(false);
    };
    let Some(gate) = task.code_review.as_ref() else {
        return Ok(false);
    };
    let Some(planning_item_uid) = state.task_uid.as_deref() else {
        return Ok(false);
    };
    let Some(ticket_feature_uid) = ticket_feature_uid(&state.ticket_text) else {
        return Ok(false);
    };
    if task.planning_item_uid.as_deref() != Some(planning_item_uid) {
        return Ok(false);
    }
    let Some(receipt) = load_receipt(dir, planning_item_uid)? else {
        return Ok(false);
    };
    if task.phase != crate::core::lifecycle::TaskPhase::Repairing
        || !receipt_matches_reviewed_candidate(
            &receipt,
            planning_item_uid,
            &ticket_feature_uid,
            state.verified_head.as_deref(),
            task,
        )
    {
        return Ok(false);
    }
    let work = crate::core::planning_work::load(planning_store)?;
    let Some(root) = direction_root(&work, latest_decision_uid) else {
        return Ok(false);
    };
    validated_latest_direction(root, task, latest_decision_uid, gate.recorded_at_unix_ms)
}

fn receipt_matches_reviewed_candidate(
    receipt: &CodeReviewReceiptV1,
    planning_item_uid: &str,
    ticket_feature_uid: &str,
    state_head: Option<&str>,
    task: &crate::core::lifecycle::TaskRecord,
) -> bool {
    receipt.task_uid == planning_item_uid
        && is_pure_review_unable(receipt)
        && receipt.feature_uid == ticket_feature_uid
        && Some(receipt.head_sha.as_str()) == state_head
        && task.implementation_sha256.as_deref() == Some(receipt.diff_hash.as_str())
        && task.reviewed_code_head_sha.as_deref() == Some(receipt.head_sha.as_str())
        && task.reviewed_code_subject_sha256.as_deref() == Some(receipt.subject_hash.as_str())
        && task.code_review.as_ref().is_some_and(|gate| {
            gate.actor == crate::core::lifecycle::GateActor::IndependentReviewer
                && gate.decision == crate::core::lifecycle::GateDecision::ChangesRequested
                && gate.subject_sha256 == receipt.diff_hash
        })
        && skip_recorded_failed_review_retry(task, receipt)
}

fn ticket_feature_uid(ticket_text: &str) -> Option<String> {
    ticket_text
        .lines()
        .find_map(|line| line.strip_prefix("Feature: "))
        .and_then(|value| {
            crate::core::workflow::feature_ids_in(value)
                .into_iter()
                .next()
        })
}

fn validated_latest_direction(
    root: &crate::core::planning_work::Work,
    task: &crate::core::lifecycle::TaskRecord,
    latest_decision_uid: &str,
    review_recorded_at_unix_ms: u64,
) -> anyhow::Result<bool> {
    let root_uid = root.uid.as_str();
    if root.parent_uid.is_some()
        || !root.kind.starts_task_intent()
        || root.task_intent_uid.as_deref() != Some(root_uid)
        || root
            .feature_uid
            .as_deref()
            .is_some_and(|uid| uid != task.feature_uid.as_str())
    {
        return Ok(false);
    }
    let Some(task_spec_sha256) = task.task_spec_sha256.as_deref() else {
        return Ok(false);
    };
    let Some(directions) = crate::core::planning_work::task_decision_bundle(
        &root.task_decisions,
        &task.task_uid,
        root_uid,
        root.task_intent_cycle_uid.as_deref(),
        &task.feature_uid,
        task_spec_sha256,
        &task.approved_plan_sha256,
    )?
    else {
        return Ok(false);
    };
    if directions.latest_decision_uid != latest_decision_uid {
        return Ok(false);
    }
    Ok(root.task_decisions.iter().any(|decision| {
        decision.decision_uid == latest_decision_uid
            && decision.source
                == crate::core::planning_work::TaskDecisionSourceV1::ExplicitImplementationDirection
            && decision.status == crate::core::planning_work::TaskDecisionStatusV1::Active
            && decision
                .affected_requirement_ids
                .iter()
                .all(|id| task.approved_requirement_ids.contains(id))
            && is_newer_direction(decision.created_at_unix_ms, review_recorded_at_unix_ms)
    }))
}

fn direction_root<'a>(
    work: &'a [crate::core::planning_work::Work],
    decision_uid: &str,
) -> Option<&'a crate::core::planning_work::Work> {
    let mut matches = work.iter().filter(|item| {
        item.parent_uid.is_none()
            && item.kind.starts_task_intent()
            && item.task_intent_uid.as_deref() == Some(item.uid.as_str())
            && item
                .task_decisions
                .iter()
                .any(|decision| decision.decision_uid == decision_uid)
    });
    let root = matches.next()?;
    matches.next().is_none().then_some(root)
}

fn is_newer_direction(created_at_unix_ms: u64, review_recorded_at_unix_ms: u64) -> bool {
    created_at_unix_ms > review_recorded_at_unix_ms
}

#[cfg(test)]
#[path = "direction/tests.rs"]
mod tests;
