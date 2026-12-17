//! Explicit responses use a separate draft from read-only clarification chat.
use super::*;

pub(super) fn paint(
    ui: &mut egui::Ui,
    surface: &mut dyn Surface,
    state: state::Presentation<'_>,
    requested_changes: bool,
) {
    paint_with_labels(
        ui,
        surface,
        state,
        requested_changes,
        if requested_changes {
            "Submit changes"
        } else {
            "Submit answer"
        },
        if requested_changes {
            "Describe the changes…"
        } else {
            "Enter your answer…"
        },
        false,
    );
}

pub(super) fn paint_guidance(
    ui: &mut egui::Ui,
    surface: &mut dyn Surface,
    state: state::Presentation<'_>,
) {
    paint_with_labels(
        ui,
        surface,
        state,
        false,
        "Submit guidance & resume",
        "Add implementation guidance before resuming…",
        true,
    );
}

fn paint_with_labels(
    ui: &mut egui::Ui,
    surface: &mut dyn Surface,
    state: state::Presentation<'_>,
    requested_changes: bool,
    submit_label: &str,
    hint: &str,
    interrupted_guidance: bool,
) {
    let id = egui::Id::new(("task_answer", state.ticket, interrupted_guidance));
    let binding_id = egui::Id::new(("interrupted_guidance_binding", state.ticket));
    let mut answer = ui
        .ctx()
        .data_mut(|data| data.get_temp::<String>(id))
        .unwrap_or_default();
    let mut binding = ui.ctx().data_mut(|data| {
        data.get_temp::<crate::ui::task_detail::InterruptedGuidanceBinding>(binding_id)
    });
    if interrupted_guidance && answer.trim().is_empty() {
        binding = None;
        ui.ctx().data_mut(|data| {
            data.remove::<crate::ui::task_detail::InterruptedGuidanceBinding>(binding_id)
        });
    }
    ui.label(if requested_changes {
        "Requested changes"
    } else {
        "Your response"
    });
    ui.add(
        egui::TextEdit::multiline(&mut answer)
            .desired_width(f32::INFINITY)
            .hint_text(hint),
    );
    ui.ctx()
        .data_mut(|data| data.insert_temp(id, answer.clone()));
    if interrupted_guidance && binding.is_none() && !answer.trim().is_empty() {
        binding = state.view.interrupted_guidance.clone();
        if let Some(binding) = &binding {
            ui.ctx()
                .data_mut(|data| data.insert_temp(binding_id, binding.clone()));
        }
    }
    if ui
        .add_enabled(
            !state.view.conversation_active
                && !answer.trim().is_empty()
                && (!interrupted_guidance
                    || state.view.implementation.as_ref().is_none_or(|record| {
                        record.status
                            != crate::core::implementation::ImplementationStatus::Implementing
                    })
                    || binding.is_some()),
            egui::Button::new(submit_label).fill(theme::BLUE),
        )
        .clicked()
    {
        let payload = if requested_changes {
            answer
        } else {
            format!("My answer: {answer}")
        };
        let before = surface.task_messages(state.ticket).len();
        if interrupted_guidance && let Some(binding) = binding {
            surface.dispatch(crate::ui::ApplicationCommand::TaskDetail(
                crate::ui::task_detail::Command::SubmitInterruptedGuidance {
                    ticket: state.ticket.to_owned(),
                    draft: payload.clone(),
                    binding,
                },
            ));
        } else {
            submit(
                surface,
                state.ticket,
                payload.clone(),
                !requested_changes && state.view.answer_context.is_some(),
            );
        }
        let messages = surface.task_messages(state.ticket);
        if messages.len() > before
            && messages[before..].iter().any(|message| {
                message.role == crate::domain::ChatRole::User
                    && message.text == payload
                    && !message.clarification
            })
        {
            ui.ctx().data_mut(|data| data.remove::<String>(id));
            if interrupted_guidance {
                ui.ctx().data_mut(|data| {
                    data.remove::<crate::ui::task_detail::InterruptedGuidanceBinding>(binding_id)
                });
            }
        }
    }
}
