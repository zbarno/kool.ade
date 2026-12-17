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
            ui.ctx().data_mut(|data| {
                data.remove::<String>(id);
            });
            if interrupted_guidance {
                ui.ctx().data_mut(|data| {
                    data.remove::<crate::ui::task_detail::InterruptedGuidanceBinding>(binding_id)
                });
            }
        }
    }
}

pub(super) fn paint_consolidated_repair_approval(
    ui: &mut egui::Ui,
    surface: &mut dyn Surface,
    state: state::Presentation<'_>,
) {
    let Some(binding) = state
        .view
        .lifecycle
        .as_ref()
        .and_then(|lifecycle| lifecycle.consolidated_repair_approval.clone())
    else {
        return;
    };
    let approval_id = egui::Id::new((
        "consolidated_repair_approval",
        state.ticket,
        binding.task_uid.as_str(),
        binding.task_revision,
        binding.review_receipt_uid.as_str(),
        binding.review_subject_sha256.as_str(),
    ));
    let answer_id = egui::Id::new(("consolidated_repair_direction", approval_id));
    let mut direction = ui
        .ctx()
        .data_mut(|data| data.get_temp::<String>(answer_id))
        .unwrap_or_default();
    let mut approve = ui
        .ctx()
        .data_mut(|data| data.get_temp::<bool>(approval_id))
        .unwrap_or(false);
    ui.separator();
    ui.label(RichText::new("One additional bounded repair").strong());
    ui.label("Review the current blocking findings and describe the correction to authorize.");
    ui.add(
        egui::TextEdit::multiline(&mut direction)
            .desired_width(f32::INFINITY)
            .hint_text("Describe the correction for this reviewed batch…"),
    );
    ui.ctx()
        .data_mut(|data| data.insert_temp(answer_id, direction.clone()));
    ui.checkbox(
        &mut approve,
        "I authorize one additional bounded repair for this review batch",
    );
    ui.ctx()
        .data_mut(|data| data.insert_temp(approval_id, approve));
    if ui
        .add_enabled(
            approve && !direction.trim().is_empty() && !state.view.conversation_active,
            egui::Button::new("Authorize and submit direction").fill(theme::BLUE),
        )
        .clicked()
    {
        let before = surface.task_messages(state.ticket).len();
        surface.dispatch(crate::ui::ApplicationCommand::TaskDetail(
            consolidated_repair_command(state.ticket, direction.clone(), binding),
        ));
        let messages = surface.task_messages(state.ticket);
        if messages.len() > before
            && messages[before..].iter().any(|message| {
                message.role == crate::domain::ChatRole::User
                    && message.text == direction
                    && !message.clarification
            })
        {
            ui.ctx().data_mut(|data| {
                data.remove::<String>(answer_id);
                data.remove::<bool>(approval_id);
            });
        }
    }
}

pub(super) fn approval_control_available(
    active: bool,
    column: usize,
    conversation_active: bool,
    _decision_sent: bool,
    binding: Option<&crate::ui::task_detail::ConsolidatedRepairApprovalBinding>,
) -> bool {
    !active && column != 4 && !conversation_active && binding.is_some()
}

fn consolidated_repair_command(
    ticket: &str,
    draft: String,
    binding: crate::ui::task_detail::ConsolidatedRepairApprovalBinding,
) -> crate::ui::task_detail::Command {
    crate::ui::task_detail::Command::SubmitConsolidatedRepairApproval {
        ticket: ticket.to_owned(),
        draft,
        binding,
    }
}

#[cfg(test)]
mod tests {
    use super::{approval_control_available, consolidated_repair_command};
    use crate::ui::task_detail::{Command, ConsolidatedRepairApprovalBinding};

    #[test]
    fn explicit_repair_control_dispatches_the_rendered_distinct_task_and_subject_binding() {
        let binding = ConsolidatedRepairApprovalBinding {
            task_uid: "00000000-0000-4000-8000-000000000301".into(),
            task_revision: 19,
            review_receipt_uid: "00000000-0000-4000-8000-000000000302".into(),
            review_subject_sha256: "b".repeat(64),
        };
        let planning_item_uid = "00000000-0000-4000-8000-000000000303";
        let command = consolidated_repair_command(
            "ticket-key",
            "Use the latest reviewed fix.".into(),
            binding.clone(),
        );
        assert!(matches!(
            command,
            Command::SubmitConsolidatedRepairApproval { ticket, draft, binding: actual }
                if ticket == "ticket-key"
                    && draft == "Use the latest reviewed fix."
                    && actual == binding
                    && actual.task_uid != planning_item_uid
                    && actual.review_subject_sha256 != "a".repeat(64)
        ));
    }

    #[test]
    fn blocked_review_can_render_explicit_approval_in_answer_mode() {
        let binding = ConsolidatedRepairApprovalBinding {
            task_uid: "lifecycle-task".into(),
            task_revision: 4,
            review_receipt_uid: "review-receipt".into(),
            review_subject_sha256: "b".repeat(64),
        };
        assert!(approval_control_available(
            false,
            1,
            false,
            true,
            Some(&binding)
        ));
        assert!(!approval_control_available(false, 1, false, true, None));
        assert!(!approval_control_available(
            true,
            1,
            false,
            false,
            Some(&binding)
        ));
        assert!(!approval_control_available(
            false,
            4,
            false,
            false,
            Some(&binding)
        ));
    }
}
