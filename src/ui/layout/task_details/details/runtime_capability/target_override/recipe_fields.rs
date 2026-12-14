use crate::ui::task_detail::RuntimeRecipeInput;

pub(super) fn paint(ui: &mut egui::Ui, label: &str, recipe: &mut RuntimeRecipeInput, build: bool) {
    ui.collapsing(label, |ui| {
        ui.horizontal(|ui| {
            ui.label("Executable ID or path");
            ui.text_edit_singleline(&mut recipe.executable_id);
        });
        ui.label("Arguments, one per line");
        ui.text_edit_multiline(&mut recipe.argv_lines);
        ui.label("Allowed environment variable names, one per line");
        ui.text_edit_multiline(&mut recipe.allowed_env_keys_lines);
        if build {
            ui.label("Optional additional Build output paths, relative to the app root, one per line. These are stage-out permissions, not captured artifacts.");
            ui.text_edit_multiline(&mut recipe.additional_build_output_paths_lines);
        }
    });
}
