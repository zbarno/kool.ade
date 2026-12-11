use crate::core::planning_work::{PlanConfirmationV1, Work, WorkStatus};
use crate::ui::Surface;

pub(super) fn paint(
    ui: &mut egui::Ui,
    surface: &mut dyn Surface,
    work: &Work,
    payload: &PlanConfirmationV1,
    planning: &[Work],
) -> bool {
    if payload.cause
        != Some(crate::core::planning_work::PlanNotReadyCause::AmbiguousTaskIntentOwnership)
    {
        return false;
    }
    ui.heading("Feature ownership needs reconciliation");
    ui.label(crate::ui::theme::helper_text(
        "Two TaskIntent roots claim this feature. Keep both roots and their histories. An operator must explicitly correct the feature link so exactly one root owns it; then reopen this card to retry readiness. Readiness retry and approval stay paused until that link is unambiguous.",
    ));
    for blocker in &payload.blockers {
        ui.label(blocker);
    }
    let roots = planning
        .iter()
        .filter(|item| {
            item.parent_uid.is_none()
                && item.kind.starts_task_intent()
                && item.feature_uid.as_deref() == Some(payload.feature_uid.as_str())
        })
        .collect::<Vec<_>>();
    if let Some(canonical_uid) = work.task_intent_uid.as_deref()
        && let Some(canonical) = roots.iter().find(|root| root.uid == canonical_uid)
    {
        for competing in roots.iter().filter(|root| root.uid != canonical_uid) {
            let has_active_or_approved_child = |root_uid: &str| {
                planning.iter().any(|item| {
                    item.task_intent_uid.as_deref() == Some(root_uid)
                        && (item.kind == crate::core::planning_work::WorkKind::TaskGeneration
                            || item.planning_workflow.is_some()
                            || item.task_intent_history.iter().any(|event| {
                                matches!(&event.kind,
                                    crate::core::planning_work::TaskIntentEventKindV1::ApprovalRecorded
                                        | crate::core::planning_work::TaskIntentEventKindV1::PlanDecisionRecorded)
                            })
                            || matches!(item.status, WorkStatus::InProgress)
                            || surface.task_chat_active(&item.key)
                            || surface.implementation_active(&item.key))
                })
            };
            let has_typed_approval = |root: &Work| {
                root.task_intent_history.iter().any(|event| {
                    matches!(&event.kind,
                        crate::core::planning_work::TaskIntentEventKindV1::ApprovalRecorded
                            | crate::core::planning_work::TaskIntentEventKindV1::PlanDecisionRecorded)
                })
            };
            let cycle_is_valid = |root: &Work| {
                root.task_intent_cycle_uid.as_ref().is_some_and(|cycle| {
                    root.task_intent_cycles
                        .iter()
                        .any(|record| &record.uid == cycle)
                })
            };
            let safe_to_offer = !surface.is_busy()
                && !surface.task_chat_active(&canonical.key)
                && !surface.task_chat_active(&competing.key)
                && !surface.implementation_active(&canonical.key)
                && !surface.implementation_active(&competing.key)
                && matches!(
                    canonical.status,
                    WorkStatus::Todo | WorkStatus::NeedsAttention | WorkStatus::InReview
                )
                && matches!(
                    competing.status,
                    WorkStatus::Todo | WorkStatus::NeedsAttention | WorkStatus::InReview
                )
                && canonical.planning_workflow.is_none()
                && competing.planning_workflow.is_none()
                && !has_typed_approval(canonical)
                && !has_typed_approval(competing)
                && cycle_is_valid(canonical)
                && cycle_is_valid(competing)
                && !has_active_or_approved_child(canonical_uid)
                && !has_active_or_approved_child(&competing.uid);
            ui.label(format!(
                "Keep {} · cycle {}. Detach {} · cycle {} as a standalone task, preserving its cycle and history.",
                canonical.uid,
                canonical.task_intent_cycle_uid.as_deref().unwrap_or("missing"),
                competing.uid,
                competing.task_intent_cycle_uid.as_deref().unwrap_or("missing")
            ));
            for descendant in planning.iter().filter(|item| {
                item.task_intent_uid.as_deref() == Some(competing.uid.as_str())
                    && item.uid != competing.uid
            }) {
                ui.label(format!(
                    "Competing descendant {} · {:?}: {}",
                    descendant.uid, descendant.status, descendant.title
                ));
            }
            if ui
                .add_enabled(
                    safe_to_offer,
                    egui::Button::new(format!("Detach {} from this feature", competing.key)),
                )
                .clicked()
            {
                surface.dispatch(crate::ui::ApplicationCommand::ResolvePlanOwnership {
                    card_uid: Some(work.uid.clone()),
                    feature_uid: payload.feature_uid.clone(),
                    canonical_uid: canonical.uid.clone(),
                    canonical_cycle_uid: canonical
                        .task_intent_cycle_uid
                        .clone()
                        .unwrap_or_default(),
                    competing_uid: competing.uid.clone(),
                    competing_cycle_uid: competing
                        .task_intent_cycle_uid
                        .clone()
                        .unwrap_or_default(),
                });
            }
        }
    }
    true
}
