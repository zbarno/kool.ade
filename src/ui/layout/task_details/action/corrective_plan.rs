use super::*;
mod failed_checklist;

pub(super) fn paint(ui: &mut egui::Ui, surface: &mut dyn Surface, state: state::Presentation<'_>) {
    let Some(binding) = state
        .view
        .lifecycle
        .as_ref()
        .and_then(|lifecycle| lifecycle.corrective_plan_adoption.clone())
    else {
        return;
    };
    if state.active || state.column == 4 || state.view.conversation_active {
        return;
    }
    if let Some(checklist) = binding.failed_checklist.as_ref() {
        failed_checklist::paint(ui, surface, state, &binding, checklist);
        return;
    }
    let control_id = egui::Id::new((
        "adopt_corrective_plan",
        state.ticket,
        binding.task_uid.as_str(),
        binding.task_revision,
        binding.rejected_head_sha.as_str(),
        binding.rejected_diff_sha256.as_str(),
        binding.rejected_subject_sha256.as_str(),
        binding.rejected_receipt_uid.as_str(),
    ));
    let instructions_id = control_id.with("instructions");
    let mut instructions = ui
        .ctx()
        .data_mut(|data| data.get_temp::<Vec<String>>(instructions_id))
        .unwrap_or_else(|| vec![String::new(), String::new()]);
    let mut adopted = ui
        .ctx()
        .data_mut(|data| data.get_temp::<bool>(control_id))
        .unwrap_or(false);

    ui.separator();
    ui.label(RichText::new("Adopt one corrective checklist").strong());
    ui.label("This is a distinct terminal recovery action for the current rejected review.");
    ui.monospace(format!("Rejected head: {}", binding.rejected_head_sha));
    ui.monospace(format!("Rejected diff: {}", binding.rejected_diff_sha256));
    ui.monospace(format!(
        "Review subject: {}",
        binding.rejected_subject_sha256
    ));
    ui.monospace(format!("Review receipt: {}", binding.rejected_receipt_uid));
    ui.label(format!(
        "Current Manager blockers: {}",
        binding.blocking_finding_ids.join(", ")
    ));
    ui.label("Write 2 to 12 nonempty ordered instructions (maximum 2048 bytes each).");
    for (index, instruction) in instructions.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            ui.label(format!("Item {}", index + 1));
            ui.add(
                egui::TextEdit::multiline(instruction)
                    .desired_width(f32::INFINITY)
                    .hint_text("Specific instruction for the next candidate…"),
            );
        });
    }
    ui.horizontal(|ui| {
        if ui
            .add_enabled(instructions.len() < 12, egui::Button::new("Add item"))
            .clicked()
        {
            instructions.push(String::new());
        }
        if ui
            .add_enabled(
                instructions.len() > 2,
                egui::Button::new("Remove last item"),
            )
            .clicked()
        {
            instructions.pop();
        }
    });
    ui.checkbox(
        &mut adopted,
        "I explicitly adopt this new repair checklist for one additional changed candidate.",
    );
    ui.ctx().data_mut(|data| {
        data.insert_temp(instructions_id, instructions.clone());
        data.insert_temp(control_id, adopted);
    });
    let valid = crate::core::lifecycle::CorrectivePlanItemV1::direction_text(&instructions).is_ok();
    if ui
        .add_enabled(
            adopted && valid,
            egui::Button::new("Adopt corrective plan").fill(theme::BLUE),
        )
        .clicked()
        && surface.adopt_corrective_plan(state.ticket, &binding, &instructions)
    {
        ui.ctx().data_mut(|data| {
            data.remove::<Vec<String>>(instructions_id);
            data.remove::<bool>(control_id);
        });
    }
}
