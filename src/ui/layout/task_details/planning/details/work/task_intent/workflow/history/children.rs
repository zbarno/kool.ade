use crate::core::executable_workflow::{
    ChildState, DefinitionKey, ExecutionView, feature::GroupMember,
};
use std::{collections::BTreeMap, sync::Arc};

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
            type Children = Arc<Result<BTreeMap<String, GroupMember>, String>>;
            let members = ui
                .data_mut(|d| d.get_temp::<Children>(id))
                .unwrap_or_else(|| {
                    let result =
                        Arc::new(surface.workflow_group_members(key, execution, node, digest));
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
    members: &BTreeMap<String, GroupMember>,
    state: impl Fn(&str) -> Option<&'a ChildState>,
) {
    let mut incoming: BTreeMap<&str, Vec<&str>> = members
        .iter()
        .map(|(uid, member)| {
            (
                uid.as_str(),
                member.dependencies.iter().map(String::as_str).collect(),
            )
        })
        .collect();
    for (uid, member) in members {
        if let Some(parent) = &member.parent
            && let Some(edges) = incoming.get_mut(parent.as_str())
        {
            edges.push(uid);
        }
    }
    let mut positions = BTreeMap::<&str, (usize, usize)>::new();
    let mut counts = BTreeMap::<usize, usize>::new();
    while positions.len() < members.len() {
        let previous = positions.len();
        for (uid, edges) in &incoming {
            if positions.contains_key(uid) || edges.iter().any(|d| !positions.contains_key(d)) {
                continue;
            }
            let column = edges.iter().map(|e| positions[e].0 + 1).max().unwrap_or(0);
            let row = counts.entry(column).or_default();
            positions.insert(uid, (column, *row));
            *row += 1;
        }
        if previous == positions.len() {
            ui.label("Task dependencies could not be displayed.");
            return;
        }
    }
    let mut selected = ui.data_mut(|d| d.get_temp::<String>(id.with("child")));
    let pitch = egui::vec2(204., 54.);
    let size = egui::vec2(174., 42.);
    egui::ScrollArea::both()
        .id_salt(id.with("diagram"))
        .max_height(270.)
        .show(ui, |ui| {
            let rows = counts.values().max().copied().unwrap_or(1);
            let (canvas, _) = ui.allocate_exact_size(
                egui::vec2(counts.len() as f32 * pitch.x, rows as f32 * pitch.y),
                egui::Sense::hover(),
            );
            let rect = |uid: &str| {
                let (x, y) = positions[uid];
                egui::Rect::from_min_size(
                    canvas.min + egui::vec2(x as f32 * pitch.x, y as f32 * pitch.y),
                    size,
                )
            };
            for (uid, edges) in &incoming {
                for dependency in edges {
                    let start = rect(dependency).right_center();
                    ui.painter().arrow(
                        start,
                        rect(uid).left_center() - start,
                        ui.visuals().widgets.noninteractive.fg_stroke,
                    );
                }
            }
            for (uid, member) in members {
                let area = rect(uid);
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
        && let Some(child) = members.get(&uid)
    {
        ui.label(&child.title);
        if let Some(ChildState::Verified(head)) = state(&uid) {
            ui.monospace(head);
        }
        for dep in &child.dependencies {
            if let Some(task) = members.get(dep) {
                ui.label(format!("Depends on {}", task.title));
            }
        }
        if let Some(parent) = child.parent.as_ref().and_then(|id| members.get(id)) {
            ui.label(format!("Subtask of {}", parent.title));
        }
        ui.data_mut(|d| d.insert_temp(id.with("child"), uid));
    }
}
