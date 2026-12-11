use crate::app::session::Project;
use crate::core::planning_work::{WorkKind, WorkStatus};

#[cfg(test)]
#[path = "ownership_resolution/tests.rs"]
mod tests;

pub(super) fn apply(
    project: &mut Project,
    card_uid: Option<&str>,
    feature_uid: &str,
    canonical_uid: &str,
    canonical_cycle_uid: &str,
    competing_uid: &str,
    competing_cycle_uid: &str,
) -> Result<(), String> {
    let card = card_uid
        .map(|uid| {
            let card = project
                .planning_work
                .iter()
                .find(|item| item.uid == uid)
                .ok_or_else(|| "The displayed plan card no longer exists.".to_owned())?;
            let payload = card
                .plan_confirmation
                .as_ref()
                .ok_or_else(|| "The displayed plan card has no canonical binding.".to_owned())?;
            if card.kind != WorkKind::PlanConfirmation
                || payload.feature_uid != feature_uid
                || payload.cause
                    != Some(
                        crate::core::planning_work::PlanNotReadyCause::AmbiguousTaskIntentOwnership,
                    )
                || payload.ready
                || card.feature_uid.as_deref() != Some(feature_uid)
                || card.task_intent_uid.as_deref() != Some(canonical_uid)
                || card.parent_uid.as_deref() != Some(canonical_uid)
                || card.status != WorkStatus::NeedsAttention
            {
                return Err(
                    "The displayed plan card identity changed; refresh before resolving ownership."
                        .to_owned(),
                );
            }
            Ok(card)
        })
        .transpose()?;
    let canonical = project
        .planning_work
        .iter()
        .find(|item| item.uid == canonical_uid)
        .ok_or_else(|| "Canonical task target is missing.".to_owned())?;
    let competing = project
        .planning_work
        .iter()
        .find(|item| item.uid == competing_uid)
        .ok_or_else(|| "Competing task target is missing.".to_owned())?;
    let mut owners = project
        .planning_work
        .iter()
        .filter(|item| {
            item.parent_uid.is_none()
                && item.kind.starts_task_intent()
                && item.feature_uid.as_deref() == Some(feature_uid)
        })
        .map(|item| (item.uid.as_str(), item.task_intent_cycle_uid.as_deref()))
        .collect::<Vec<_>>();
    owners.sort();
    let feature_tail = feature_uid
        .replace('-', "")
        .chars()
        .take(12)
        .collect::<String>();
    let cycle_segment = canonical_cycle_uid
        .replace('-', "")
        .chars()
        .take(8)
        .collect::<String>();
    let expected_card_key = format!("plan-confirmation-{feature_tail}-{cycle_segment}");
    if owners.len() < 2
        || !owners.contains(&(canonical_uid, Some(canonical_cycle_uid)))
        || !owners.contains(&(competing_uid, Some(competing_cycle_uid)))
        || card.is_some_and(|card| {
            card.key != expected_card_key
                || card.task_intent_cycle_uid.as_deref() != Some(canonical_cycle_uid)
                || !card.task_intent_cycle_uid.as_ref().is_some_and(|cycle| {
                    project
                        .planning_work
                        .iter()
                        .find(|item| item.uid == canonical_uid)
                        .is_some_and(|root| {
                            root.task_intent_cycles
                                .iter()
                                .any(|entry| &entry.uid == cycle)
                        })
                })
        })
    {
        return Err("The current canonical plan card no longer contains this ownership blocker and cycle; refresh before resolving ownership.".into());
    }
    if card.is_none()
        && project.planning_work.iter().any(|item| {
            item.kind == WorkKind::PlanConfirmation
                && item.feature_uid.as_deref() == Some(feature_uid)
        })
    {
        return Err("Ownership shape changed; refresh before resolving ownership.".into());
    }
    if canonical.task_intent_cycle_uid.as_deref() != Some(canonical_cycle_uid)
        || competing.task_intent_cycle_uid.as_deref() != Some(competing_cycle_uid)
        || canonical.feature_uid.as_deref() != Some(feature_uid)
        || competing.feature_uid.as_deref() != Some(feature_uid)
    {
        return Err("Task or cycle identity changed since this action was displayed.".into());
    }
    if clarification_planner_conflicts(
        project.activity.clarification_planner.is_some(),
        project.activity.clarification_planner_identity.as_ref(),
        project.activity.pending_clarification_planner.as_ref(),
        feature_uid,
    ) {
        return Err("Clarification Planner work is active or queued for this feature; ownership cannot be changed now.".into());
    }
    if project.active_turn.is_some()
        || card.is_some_and(|card| project.task_turns.contains_key(&card.key))
        || project.task_turns.contains_key(&canonical.key)
        || project.task_turns.contains_key(&competing.key)
        || card
            .is_some_and(|card| project.active_planning_work.as_deref() == Some(card.key.as_str()))
        || project.active_implementations.contains_key(&canonical.key)
        || project.active_implementations.contains_key(&competing.key)
        || project
            .active_planning_work
            .as_deref()
            .is_some_and(|key| key == canonical.key || key == competing.key)
        || canonical.status == WorkStatus::InProgress
        || competing.status == WorkStatus::InProgress
        || canonical.planning_workflow.is_some()
    {
        return Err("The readiness card or a selected task has active planning or implementation work; ownership cannot be changed now.".into());
    }
    if project.planning_work.iter().any(|item| {
        item.task_intent_uid.as_deref() == Some(competing_uid)
            && item.kind == WorkKind::TaskGeneration
    }) {
        return Err(
            "The competing task has task-generation approval state; it cannot be detached safely."
                .into(),
        );
    }
    let feature_id = project
        .state
        .active_features
        .iter()
        .filter_map(|(id, body)| {
            let identity = crate::domain::ArtifactIdentity::from_markdown(body)
                .ok()
                .flatten()?;
            let metadata = crate::domain::ChangeMetadata::from_markdown(body)
                .ok()
                .flatten()?;
            (identity.uid == feature_uid
                && metadata.uid == feature_uid
                && identity.display_id == *id
                && metadata.display_id == *id
                && metadata.status != crate::domain::ChangeStatus::Abandoned)
                .then_some(id.as_str())
        })
        .collect::<Vec<_>>();
    if feature_id.len() != 1 {
        return Err("The exact active feature identity and status could not be verified; ownership cannot be changed safely.".into());
    }
    let feature_id = feature_id[0];
    if crate::core::workflow::feature_approved(
        &project.state.planning_store,
        &project.state.workflow,
        feature_id,
    ) {
        return Err(
            "This feature has a durable approval receipt; ownership cannot be changed safely."
                .into(),
        );
    }
    if project.state.workflow.task_batches.iter().any(|batch| {
        batch
            .identity
            .as_ref()
            .is_some_and(|identity| identity.uid == feature_uid)
            || crate::core::workflow::feature_ids_in(&batch.feature)
                .iter()
                .any(|id| id == feature_id)
    }) {
        return Err("This feature has a durable task-generation record; ownership cannot be changed safely.".into());
    }
    for child in project.planning_work.iter().filter(|item| {
        item.task_intent_uid.as_deref() == Some(competing_uid)
            || item.task_intent_uid.as_deref() == Some(canonical_uid)
    }) {
        if project.task_turns.contains_key(&child.key)
            || project.active_implementations.contains_key(&child.key)
            || project.active_planning_work.as_deref() == Some(child.key.as_str())
            || matches!(child.status, WorkStatus::InProgress)
            || child.planning_workflow.is_some()
            || child.kind == WorkKind::TaskGeneration
            || child.task_intent_history.iter().any(|event| {
                matches!(
                    &event.kind,
                    crate::core::planning_work::TaskIntentEventKindV1::ApprovalRecorded
                        | crate::core::planning_work::TaskIntentEventKindV1::PlanDecisionRecorded
                )
            })
        {
            return Err(format!(
                "Child task {} has active planning or implementation work; ownership cannot be changed safely.",
                child.uid
            ));
        }
    }
    let lifecycle = crate::core::lifecycle::LifecycleStore::new(&project.state.planning_store);
    for item in project.planning_work.iter().filter(|item| {
        item.task_intent_uid.as_deref() == Some(canonical_uid)
            || item.task_intent_uid.as_deref() == Some(competing_uid)
    }) {
        let task = lifecycle
            .task_for_planning_item(&item.uid)
            .map_err(|error| {
                format!(
                    "Durable task ownership could not be verified for {}; ownership cannot be changed safely: {error}",
                    item.uid
                )
            })?;
        if task.is_some() {
            return Err(format!(
                "Task {} has durable review or implementation ownership; the feature link cannot be changed safely.",
                item.uid
            ));
        }
    }
    let mut updated = project.planning_work.clone();
    crate::core::planning_work::resolve_competing_root(
        &mut updated,
        canonical_uid,
        canonical_cycle_uid,
        competing_uid,
        competing_cycle_uid,
    )
    .map_err(|error| error.to_string())?;
    let baseline = project.state.baseline_planning_revision.clone();
    let revision = crate::core::planning_work::save_expected(
        &project.state.planning_store,
        &updated,
        &baseline,
    )
    .map_err(|error| {
        format!("Ownership was not changed because planning state advanced: {error}")
    })?;
    project.state.baseline_planning_revision = revision;
    project.planning_work = crate::core::planning_work::load(&project.state.planning_store)
        .map_err(|error| {
            format!(
                "Ownership was saved, but the updated planning projection could not reload: {error}"
            )
        })?;
    let saved_canonical = project
        .planning_work
        .iter()
        .find(|item| item.uid == canonical_uid);
    let saved_competing = project
        .planning_work
        .iter()
        .find(|item| item.uid == competing_uid);
    if saved_canonical.is_none_or(|item| {
        item.feature_uid.as_deref() != Some(feature_uid)
            || item.task_intent_cycle_uid.as_deref() != Some(canonical_cycle_uid)
    }) || saved_competing.is_none_or(|item| {
        item.feature_uid.is_some()
            || item.task_intent_cycle_uid.as_deref() != Some(competing_cycle_uid)
    }) {
        return Err("Ownership was saved, but the reloaded planning state does not match the selected resolution.".into());
    }
    let effects = super::plan_confirmation_sync::sync_with_prompt_claim(project, false);
    project.activity.pending.extend(effects.announcements);
    Ok(())
}

fn clarification_planner_conflicts(
    active: bool,
    identity: Option<&(String, u64, String)>,
    pending: Option<&(String, u64)>,
    feature_uid: &str,
) -> bool {
    (active && identity.is_none_or(|(uid, _, _)| uid == feature_uid))
        || pending.is_some_and(|(uid, _)| uid == feature_uid)
}
