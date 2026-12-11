use crate::core::planning_work::Work;

pub(super) fn is_ambiguous(work: &Work, planning: &[Work]) -> bool {
    work.feature_uid.as_deref().is_some_and(|feature_uid| {
        planning
            .iter()
            .filter(|item| {
                item.parent_uid.is_none()
                    && item.kind.starts_task_intent()
                    && item.feature_uid.as_deref() == Some(feature_uid)
            })
            .count()
            > 1
    })
}

pub(super) fn paint_paused_notice(
    ui: &mut egui::Ui,
    surface: &mut dyn crate::ui::Surface,
    work: &Work,
    planning: &[Work],
) {
    ui.label(crate::ui::theme::section_heading("Plan approval paused"));
    ui.label(crate::ui::theme::helper_text(
        "Multiple TaskIntent roots claim this feature. No root is assumed canonical. Select the exact root and cycle to keep, then choose the competing root to detach. Approval stays paused until ownership is resolved.",
    ));
    let Some(feature_uid) = work.feature_uid.as_deref() else {
        return;
    };
    let roots = planning
        .iter()
        .filter(|item| {
            item.parent_uid.is_none()
                && item.kind.starts_task_intent()
                && item.feature_uid.as_deref() == Some(feature_uid)
        })
        .collect::<Vec<_>>();
    if planning.iter().any(|item| {
        item.kind == crate::core::planning_work::WorkKind::PlanConfirmation
            && item.feature_uid.as_deref() == Some(feature_uid)
    }) {
        return;
    }
    for keep in &roots {
        let Some(keep_cycle) = keep.task_intent_cycle_uid.as_deref() else {
            continue;
        };
        if !keep
            .task_intent_cycles
            .iter()
            .any(|cycle| cycle.uid == keep_cycle)
        {
            continue;
        }
        ui.label(format!(
            "Explicitly keep {} · cycle {}",
            keep.uid, keep_cycle
        ));
        for detach in roots.iter().filter(|item| item.uid != keep.uid) {
            let Some(detach_cycle) = detach.task_intent_cycle_uid.as_deref() else {
                continue;
            };
            if !detach
                .task_intent_cycles
                .iter()
                .any(|cycle| cycle.uid == detach_cycle)
            {
                continue;
            }
            if ui
                .button(format!(
                    "Keep {} / {}; detach {} / {}",
                    keep.key, keep_cycle, detach.key, detach_cycle
                ))
                .clicked()
            {
                surface.dispatch(crate::ui::ApplicationCommand::ResolvePlanOwnership {
                    card_uid: None,
                    feature_uid: feature_uid.to_owned(),
                    canonical_uid: keep.uid.clone(),
                    canonical_cycle_uid: keep_cycle.to_owned(),
                    competing_uid: detach.uid.clone(),
                    competing_cycle_uid: detach_cycle.to_owned(),
                });
            }
        }
    }
}
