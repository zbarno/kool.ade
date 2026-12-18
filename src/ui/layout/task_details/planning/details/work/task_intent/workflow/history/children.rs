use crate::core::executable_workflow::{
    ChildState, DefinitionKey, ExecutionView, feature::GroupMember,
};
use std::sync::Arc;
mod layout;
use layout::Diagram;

pub(super) fn paint(
    ui: &mut egui::Ui,
    surface: &dyn crate::ui::Surface,
    key: DefinitionKey,
    execution: uuid::Uuid,
    node: &str,
    digest: &str,
    view: &ExecutionView,
) {
    let id = ui.make_persistent_id(("group children", key.task_intent, execution, node, digest));
    egui::CollapsingHeader::new("Implementation tasks")
        .id_salt(id)
        .show(ui, |ui| {
            type Children = Arc<Result<Diagram, String>>;
            let members = ui
                .data_mut(|d| d.get_temp::<Children>(id))
                .unwrap_or_else(|| {
                    let result = Arc::new(
                        surface
                            .workflow_group_members(key, execution, node, digest)
                            .and_then(Diagram::new),
                    );
                    ui.data_mut(|d| d.insert_temp(id, result.clone()));
                    result
                });
            match members.as_ref() {
                Err(error) => {
                    ui.label(error);
                }
                Ok(members) => draw(ui, id, members, |uid| {
                    let uid = uuid::Uuid::parse_str(uid).ok()?;
                    Some(&view.child_attempts.get(&(node.to_owned(), uid))?.state)
                }),
            }
        });
}

fn draw<'a>(
    ui: &mut egui::Ui,
    id: egui::Id,
    diagram: &Diagram,
    state: impl Fn(&str) -> Option<&'a ChildState>,
) {
    let mut selected = ui.data_mut(|d| d.get_temp::<String>(id.with("child")));
    egui::ScrollArea::both()
        .id_salt(id.with("diagram"))
        .max_height(270.)
        .show(ui, |ui| {
            let (canvas, _) = ui.allocate_exact_size(diagram.size, egui::Sense::hover());
            let offset = canvas.min.to_vec2();
            for &(from, to) in &diagram.edges {
                let start = diagram.rects[from].right_center() + offset;
                let end = diagram.rects[to].left_center() + offset;
                let tip = (end - start).length().min(32.0);
                if ui.is_rect_visible(egui::Rect::from_two_pos(start, end).expand(tip + 1.0)) {
                    let painter = ui.painter();
                    let stroke = ui.visuals().widgets.noninteractive.fg_stroke;
                    let tail = end - (end - start).normalized() * tip;
                    painter.line_segment([start, tail], stroke);
                    painter.arrow(tail, end - tail, stroke);
                }
            }
            for ((uid, member), area) in diagram.members.iter().zip(&diagram.rects) {
                let area = area.translate(offset);
                if ui.is_rect_visible(area)
                    && ui
                        .put(
                            area,
                            egui::Button::new(match state(uid) {
                                Some(ChildState::Running) => format!("Running · {}", member.title),
                                Some(ChildState::Verified(_)) => {
                                    format!("Verified · {}", member.title)
                                }
                                Some(ChildState::Stopped) => format!("Stopped · {}", member.title),
                                Some(ChildState::RemoteRecovery { .. }) => {
                                    format!("Recovery needed · {}", member.title)
                                }
                                Some(ChildState::RetryReady { .. }) => {
                                    format!("Retry ready · {}", member.title)
                                }
                                None => member.title.clone(),
                            })
                            .truncate()
                            .selected(selected.as_ref() == Some(uid)),
                        )
                        .clicked()
                {
                    selected = Some(uid.clone());
                }
            }
        });
    if let Some(uid) = selected
        && let Some(child) = diagram.members.get(&uid)
    {
        ui.label(&child.title);
        if let Some(ChildState::Verified(head)) = state(&uid) {
            ui.monospace(head);
        }
        if let Some(ChildState::RemoteRecovery {
            execution,
            observed,
        }) = state(&uid)
        {
            if let Some(state) = observed {
                ui.label(format!("Last observed worker state: {state:?}"));
            } else {
                ui.label("The original worker outcome is unknown.");
            }
            ui.monospace(execution.to_string());
        }
        if let Some(ChildState::RetryReady { execution, .. }) = state(&uid) {
            ui.label("The previous worker failure was reconciled; this task can be retried through the reviewed workflow.");
            ui.monospace(execution.to_string());
        }
        for dep in &child.dependencies {
            if let Some(task) = diagram.members.get(dep) {
                ui.label(format!("Depends on {}", task.title));
            }
        }
        if let Some(parent) = child.parent.as_ref().and_then(|id| diagram.members.get(id)) {
            ui.label(format!("Subtask of {}", parent.title));
        }
        ui.data_mut(|d| d.insert_temp(id.with("child"), uid));
    }
}

#[cfg(test)]
mod tests;
