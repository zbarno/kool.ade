use super::{Work, WorkStatus};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnershipResolution {
    pub canonical_uid: String,
    pub canonical_cycle_uid: String,
    pub competing_uid: String,
    pub competing_cycle_uid: String,
}

/// Detach one explicitly selected competing feature root. The caller must
/// revalidate identities and busy state immediately before saving.
pub fn resolve_competing_root(
    work: &mut [Work],
    canonical_uid: &str,
    canonical_cycle_uid: &str,
    competing_uid: &str,
    competing_cycle_uid: &str,
) -> anyhow::Result<OwnershipResolution> {
    anyhow::ensure!(
        canonical_uid != competing_uid,
        "Selected task targets must be different."
    );
    let canonical = work
        .iter()
        .position(|item| item.uid == canonical_uid)
        .ok_or_else(|| anyhow::anyhow!("Canonical task target {canonical_uid} is missing."))?;
    let competing = work
        .iter()
        .position(|item| item.uid == competing_uid)
        .ok_or_else(|| anyhow::anyhow!("Competing task target {competing_uid} is missing."))?;
    let feature_uid = work[canonical]
        .feature_uid
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!("Canonical task target has no feature binding."))?;
    let root_is_valid = |item: &Work| {
        item.parent_uid.is_none()
            && item.kind.starts_task_intent()
            && item.task_intent_root_uid() == Some(item.uid.as_str())
    };
    anyhow::ensure!(
        root_is_valid(&work[canonical]),
        "Canonical task target is not a consistent TaskIntent root."
    );
    anyhow::ensure!(
        root_is_valid(&work[competing]),
        "Competing task target is not a consistent TaskIntent root."
    );
    anyhow::ensure!(
        work[canonical].feature_uid.as_deref() == Some(feature_uid),
        "Canonical feature binding changed."
    );
    anyhow::ensure!(
        work[competing].feature_uid.as_deref() == Some(feature_uid),
        "Competing feature binding does not match the canonical feature."
    );
    anyhow::ensure!(
        work[canonical].task_intent_cycle_uid.as_deref() == Some(canonical_cycle_uid),
        "Canonical cycle identity changed or is missing."
    );
    anyhow::ensure!(
        work[competing].task_intent_cycle_uid.as_deref() == Some(competing_cycle_uid),
        "Competing cycle identity changed or is missing."
    );
    anyhow::ensure!(
        work[canonical].task_intent_uid.as_deref() == Some(canonical_uid)
            && work[competing].task_intent_uid.as_deref() == Some(competing_uid),
        "TaskIntent root binding is inconsistent."
    );
    let has_typed_approval = |item: &Work| {
        item.task_intent_history.iter().any(|event| {
            matches!(
                &event.kind,
                super::super::TaskIntentEventKindV1::ApprovalRecorded
                    | super::super::TaskIntentEventKindV1::PlanDecisionRecorded
            )
        })
    };
    anyhow::ensure!(
        !has_typed_approval(&work[canonical]),
        "Canonical task has a durable typed approval marker; ownership cannot be changed safely."
    );
    for (index, root_uid, cycle_uid) in [
        (canonical, canonical_uid, canonical_cycle_uid),
        (competing, competing_uid, competing_cycle_uid),
    ] {
        let root = &work[index];
        anyhow::ensure!(
            root.task_intent_cycles
                .iter()
                .any(|cycle| cycle.uid == cycle_uid),
            "Task target {root_uid} has no matching persisted cycle record."
        );
    }
    anyhow::ensure!(
        !matches!(work[competing].status, WorkStatus::InProgress)
            && matches!(
                work[competing].status,
                WorkStatus::Todo | WorkStatus::NeedsAttention | WorkStatus::InReview
            )
            && work[competing].planning_workflow.is_none()
            && !has_typed_approval(&work[competing]),
        "Competing task is active, approved, implementing, or terminal; it cannot be detached safely."
    );
    anyhow::ensure!(
        work[competing].planning_workflow.is_none(),
        "Competing task has an active planning workflow and cannot be detached safely."
    );
    let mut descendants = Vec::new();
    let mut frontier = vec![competing_uid.to_owned()];
    while let Some(parent_uid) = frontier.pop() {
        for (index, child) in work
            .iter()
            .enumerate()
            .filter(|(_, item)| item.parent_uid.as_deref() == Some(parent_uid.as_str()))
        {
            anyhow::ensure!(
                !descendants.contains(&index),
                "TaskIntent child graph contains a cycle or duplicate parent link."
            );
            descendants.push(index);
            frontier.push(child.uid.clone());
        }
    }
    for root_uid in [canonical_uid, competing_uid] {
        for child in work.iter().filter(|item| {
            item.task_intent_uid.as_deref() == Some(root_uid) && item.uid != root_uid
        }) {
            anyhow::ensure!(
                root_uid == canonical_uid
                    || descendants
                        .iter()
                        .any(|index| work[*index].uid == child.uid),
                "Child task {} has an inconsistent parent reference; no references were changed.",
                child.uid
            );
        }
    }
    for index in &descendants {
        let child = &work[*index];
        let child_uid = &child.uid;
        anyhow::ensure!(
            child.task_intent_uid.as_deref() == Some(competing_uid)
                && child
                    .task_intent_cycle_uid
                    .as_deref()
                    .is_some_and(|uid| work[competing]
                        .task_intent_cycles
                        .iter()
                        .any(|cycle| cycle.uid == uid)),
            "Child task {child_uid} has missing or inconsistent root/cycle bindings; no references were changed."
        );
        anyhow::ensure!(
            child
                .feature_uid
                .as_deref()
                .is_none_or(|uid| uid == feature_uid),
            "Child task {child_uid} has a conflicting feature binding; no references were changed."
        );
        anyhow::ensure!(
            !matches!(child.status, WorkStatus::InProgress)
                && child.planning_workflow.is_none()
                && child.kind != super::super::WorkKind::TaskGeneration
                && !has_typed_approval(child),
            "Child task {child_uid} has active workflow, approval, or generation state; no references were changed."
        );
    }
    // The root and its descendants remain intact; only feature links are removed.
    work[competing].feature_uid = None;
    work[competing].feature_id = None;
    for index in descendants {
        work[index].feature_uid = None;
        work[index].feature_id = None;
    }
    Ok(OwnershipResolution {
        canonical_uid: canonical_uid.to_owned(),
        canonical_cycle_uid: canonical_cycle_uid.to_owned(),
        competing_uid: competing_uid.to_owned(),
        competing_cycle_uid: competing_cycle_uid.to_owned(),
    })
}
