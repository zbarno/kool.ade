use crate::ui::Surface;

pub(super) fn paint(
    ui: &mut egui::Ui,
    surface: &mut dyn Surface,
    work: &crate::core::planning_work::Work,
    board: &crate::ui::planning_board::ViewModel,
) {
    let Some(card) = board.planner_references.get(&work.key) else {
        return;
    };
    ui.collapsing("Imported Planner reference", |ui| {
        ui.label("Choose one imported text file to make available to Planner for this exact plan and repository revision.");
        if !card.supported {
            ui.colored_label(crate::ui::theme::WARNING, "Private Planner references are available on Linux hosts with a supported local runtime.");
            return;
        }
        if let Some(error) = &card.error {
            ui.colored_label(crate::ui::theme::WARNING, error);
        }
        if let Some(selected) = &card.selected {
            ui.horizontal(|ui| {
                ui.label(format!(
                    "Selected · {} · {} bytes · SHA-256 {}",
                    selected.relative_path,
                    selected.byte_len,
                    selected.sha256.chars().take(12).collect::<String>()
                ));
                if ui.button("Remove").clicked() {
                    surface.dispatch(crate::ui::ApplicationCommand::ClearPlannerReference {
                        work_key: card.work_key.clone(),
                        expected_revision: card.expected_revision.clone(),
                    });
                }
            });
        } else if card.error.is_none() {
            ui.label("No imported text file is selected for this plan.");
        }
        for (path, bytes) in card.imports.iter().take(5) {
            ui.horizontal(|ui| {
                ui.label(format!("{path} · {bytes} bytes"));
                if card.selected.as_ref().is_none_or(|item| item.relative_path != *path)
                    && ui
                        .add_enabled(card.error.is_none(), egui::Button::new("Select"))
                        .clicked()
                {
                    surface.dispatch(crate::ui::ApplicationCommand::SelectPlannerReference {
                        work_key: card.work_key.clone(),
                        relative_path: path.clone(),
                        expected_revision: card.expected_revision.clone(),
                    });
                }
            });
        }
        if card.imports.len() > 5 {
            ui.weak(format!("{} more imports hidden", card.imports.len() - 5));
        } else if card.imports.is_empty() && card.error.is_none() {
            ui.weak("Import a text document from Project settings first.");
        }
    });
}
