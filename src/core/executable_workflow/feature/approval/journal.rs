//! Approval evidence from one completed planning journal, independent of its selection.
use super::*;
use crate::core::lifecycle::GateReceipt;

pub(in crate::core::executable_workflow::feature) fn exact_operator_receipt<'a>(
    store: &PlanningStore,
    key: DefinitionKey,
    snapshot: &PlanSnapshotV1,
    events: &'a [ObservedEvent],
) -> anyhow::Result<Option<&'a GateReceipt>> {
    if key.phase != SourceFile::Planning
        || snapshot.original_goal_ref != format!("task_intent:{}#original_goal", key.task_intent)
        || !matches!(
            events.last().map(|event| &event.transition),
            Some(Transition::Completed)
        )
    {
        return Ok(None);
    }
    let Some(user) =
        crate::core::lifecycle::plan_snapshot::user_confirmation_receipt(store, snapshot)?
    else {
        return Ok(None);
    };
    let Some(reviewer) =
        crate::core::lifecycle::plan_snapshot::plan_review_receipt(store, snapshot)?
    else {
        return Ok(None);
    };
    let reviewed = events.iter().any(|event| {
        matches!(&event.transition,
        Transition::PlanReviewed { evidence, .. }
            if evidence.sha256 == snapshot.content_hash
                && evidence.snapshot.to_string() == snapshot.uid
                && evidence.user_confirmation.to_string() == user.receipt_uid
                && evidence.independent_review.to_string() == reviewer.receipt_uid)
    });
    if !reviewed {
        return Ok(None);
    }
    let task_ref = format!("task_intent:{}", key.task_intent);
    let review_ref = format!("independent_review:{}", reviewer.receipt_uid);
    Ok(events.iter().find_map(|event| match &event.transition {
        Transition::PlanApprovalRecorded {
            subject, receipt, ..
        } if subject == &snapshot.content_hash
            && receipt.subject_uid == snapshot.uid
            && receipt.evidence_refs.contains(&task_ref)
            && receipt.evidence_refs.contains(&review_ref) =>
        {
            Some(receipt.as_ref())
        }
        _ => None,
    }))
}
